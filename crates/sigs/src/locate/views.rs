use std::collections::HashMap;

use iced_x86::{
   Decoder,
   DecoderOptions,
   Mnemonic,
   OpKind,
};

use crate::{
   Found,
   index::{
      Func,
      Index,
      Native,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
   },
};

const ENTITY: &str = "gpui::app::entity_map::Entity<";

const OUTGOING: isize = 0x100;

const WRAPPER: usize = 0x200;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ViewEntry {
   pub name:   String,
   pub entity: bool,
   pub render: usize,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Views {
   pub cached:      usize,
   pub calls:       usize,
   pub placeholder: usize,
   pub update:      usize,
   pub entries:     Vec<ViewEntry>,
   pub checked:     usize,
   pub unnamed:     Vec<usize>,
}

fn named_calls<'a>(
   ix: &'a Index<'_>,
   func: &Func<'_>,
   ptr: Option<Reg>,
   len: Option<Reg>,
) -> Vec<(usize, &'a str)> {
   let (Some(ptr), Some(len)) = (ptr, len) else {
      return Vec::new();
   };
   let mut found = Vec::new();
   flow::walk(ix.isa, &func.steps(), |_, step, regs| {
      let Op::Call(callee) = step.op else {
         return;
      };
      let (Val::Addr(ptr), Val::Imm(len)) = (regs[usize::from(ptr)], regs[usize::from(len)]) else {
         return;
      };
      let text = usize::try_from(len)
         .ok()
         .filter(|len| (1..0x400).contains(len))
         .and_then(|len| ix.image.read(ptr, len))
         .and_then(|bytes| std::str::from_utf8(bytes).ok());
      found.extend(text.map(|text| (callee, text)));
   });
   found
}

fn type_path(text: &str) -> bool {
   let plain = text.split('<').next().unwrap_or_default();
   plain.contains("::")
      && !plain.contains(' ')
      && plain
         .rsplit("::")
         .next()
         .is_some_and(|last| last.starts_with(|c: char| c.is_ascii_uppercase()))
}

fn commonest<'a>(calls: impl IntoIterator<Item = &'a (usize, &'a str)>) -> Option<usize> {
   let mut tally = HashMap::<usize, usize>::new();
   for &(callee, text) in calls {
      if type_path(text) {
         *tally.entry(callee).or_default() += 1;
      }
   }
   tally
      .into_iter()
      .max_by_key(|&(callee, count)| (count, callee))
      .map(|(callee, _)| callee)
}

fn passed<'a>(calls: Option<&Vec<(usize, &'a str)>>, callee: usize) -> Vec<&'a str> {
   let mut names = calls
      .into_iter()
      .flatten()
      .filter(|&&(to, _)| to == callee)
      .map(|&(_, text)| text)
      .collect::<Vec<&str>>();
   names.sort_unstable();
   names.dedup();
   names
}

struct Site<'ix> {
   func: Func<'ix>,
   slot: isize,
   call: usize,
}

fn sites<'ix>(ix: &'ix Index<'ix>, cached: usize) -> Vec<Site<'ix>> {
   let width = ix.image.pointer_width;
   let word = |at: usize, slot: usize| ix.image.read_usize(at + slot * width);
   let vtable = |at: usize| {
      let (Some(size), Some(align), Some(once), Some(call)) =
         (word(at, 1), word(at, 2), word(at, 3), word(at, 4))
      else {
         return None;
      };
      (size < 0x1000 && align.is_power_of_two() && ix.image.is_code(once) && ix.image.is_code(call))
         .then_some(call)
   };
   let sp = usize::from(ix.isa.sp());
   let mut calls = ix
      .call_sites(cached)
      .into_iter()
      .filter_map(|site| ix.function(site).map(|func| (func, site)))
      .collect::<Vec<_>>();
   calls.sort_unstable_by_key(|&(func, site)| (func.start, site));
   calls
      .into_iter()
      .filter_map(|(func, site)| {
         let mut stores = HashMap::<isize, Val>::new();
         let mut found = None;
         flow::walk(ix.isa, &func.steps(), |_, step, regs| {
            if step.at == site
               && let Val::Stack(top) = regs[sp]
            {
               found = stores
                  .iter()
                  .filter(|&(&at, _)| (top..top + OUTGOING).contains(&at))
                  .filter_map(|(&at, &val)| {
                     match val {
                        Val::Addr(table) => vtable(table).map(|call| (at - top, call)),
                        _ => None,
                     }
                  })
                  .max_by_key(|&(slot, _)| slot);
            }
            if let Op::Store {
               value: Value::Reg(value),
               base,
               offset,
               size: 8,
            } = step.op
               && let Val::Stack(at) = regs[usize::from(base)]
            {
               stores.insert(at + offset, regs[usize::from(value)]);
            }
            if matches!(step.native, Native::X86(Mnemonic::Push))
               && let Val::Stack(top) = regs[sp]
            {
               let value = pushed(ix, step).map_or(Val::Unknown, |reg| regs[usize::from(reg)]);
               stores.insert(top - 8, value);
            }
         });
         found.map(|(slot, call)| Site { func, slot, call })
      })
      .collect()
}

fn pushed(ix: &Index<'_>, step: &Step) -> Option<Reg> {
   let code = ix.image.read(step.at, usize::from(step.len))?;
   let insn = Decoder::new(64, code, DecoderOptions::NONE).decode();
   let reg = insn.op0_register();
   (insn.op0_kind() == OpKind::Register && reg.is_gpr64())
      .then(|| Reg::try_from(reg.number()).ok())?
}

pub fn views(ix: &Index<'_>) -> Found<Views> {
   let cached = ix
      .literal(b"a cached view is entity-backed")
      .one("cached view helper")?;
   let mut sites = sites(ix, cached.start);
   let mut slots = HashMap::<isize, usize>::new();
   for site in &sites {
      *slots.entry(site.slot).or_default() += 1;
   }
   let (&slot, _) = slots
      .iter()
      .max_by_key(|&(&slot, &count)| (count, slot))
      .ok_or_else(|| format!("no render closure passed to {cached:?}"))?;
   sites.retain(|site| site.slot == slot);

   let named = |func: &Func<'_>| named_calls(ix, func, ix.isa.slot_arg(0), ix.isa.slot_arg(1));
   let mut own = HashMap::<usize, Vec<(usize, &str)>>::new();
   let mut outer = HashMap::<usize, Vec<(usize, &str)>>::new();
   for site in &sites {
      own.entry(site.func.start)
         .or_insert_with(|| named(&site.func));
      outer
         .entry(site.func.start)
         .or_insert_with(|| site.func.callers().iter().flat_map(named).collect());
   }
   let placeholder = commonest(own.values().chain(outer.values()).flatten())
      .ok_or("no type name passed near the closures")?;

   let mut updates = HashMap::<usize, Vec<(usize, &str)>>::new();
   let named_update = |func: &Func<'_>| named_calls(ix, func, ix.isa.arg(2), ix.isa.arg(3));
   for site in &sites {
      updates.entry(site.call).or_insert_with(|| {
         let Ok(func) = ix.func(site.call) else {
            return Vec::new();
         };
         let own = named_update(&func);
         if !own.is_empty() {
            return own;
         }
         func
            .calls()
            .into_iter()
            .filter_map(|callee| ix.func(callee).ok())
            .filter(|callee| callee.size() < WRAPPER)
            .flat_map(|callee| named_update(&callee))
            .collect()
      });
   }
   let update =
      commonest(updates.values().flatten()).ok_or("no type name updated in the closures")?;

   let (mut entries, mut unnamed, mut checked) = (Vec::new(), Vec::new(), 0);
   for site in &sites {
      let mut built = passed(own.get(&site.func.start), placeholder);
      if built.is_empty() {
         built = passed(outer.get(&site.func.start), placeholder);
      }
      let [built] = built[..] else {
         unnamed.push(site.call);
         continue;
      };
      let view = built
         .strip_prefix(ENTITY)
         .and_then(|inner| inner.strip_suffix('>'));
      if let Some(view) = view
         && let updated = passed(updates.get(&site.call), update)
         && !updated.is_empty()
      {
         if !updated.contains(&view) {
            return Err(format!(
               "render closure {:#x} is built for {view} but updates {updated:?}",
               site.call
            ));
         }
         checked += 1;
      }
      entries.push(ViewEntry {
         name:   view.unwrap_or(built).to_owned(),
         entity: view.is_some(),
         render: site.call,
      });
   }
   entries.sort_unstable_by(|a, b| a.render.cmp(&b.render).then(a.name.cmp(&b.name)));
   entries.dedup_by(|a, b| a.render == b.render && a.name == b.name);
   let mut folded = entries
      .windows(2)
      .filter(|pair| pair[0].render == pair[1].render)
      .map(|pair| pair[0].render)
      .collect::<Vec<usize>>();
   folded.dedup();
   entries.retain(|entry| !folded.contains(&entry.render));
   unnamed.extend(folded);
   entries.sort_unstable_by(|a, b| a.name.cmp(&b.name).then(a.render.cmp(&b.render)));
   Ok(Views {
      cached: cached.start,
      calls: ix.call_sites(cached.start).len(),
      placeholder,
      update,
      entries,
      checked,
      unnamed,
   })
}
