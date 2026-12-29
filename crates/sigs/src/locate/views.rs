use std::collections::{
   BTreeMap,
   HashMap,
};

use iced_x86::{
   Mnemonic,
   OpKind,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Native,
      Reg,
      Step,
      Value,
      flow::Val,
   },
   pick::Pick,
};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ViewSpot {
   pub name:   String,
   pub entity: bool,
   pub render: usize,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ViewList {
   pub helper:  ViewHelper,
   pub named:   Vec<ViewSpot>,
   pub checked: usize,
   pub unnamed: Vec<usize>,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ViewHelper {
   pub func:        usize,
   pub calls:       usize,
   pub placeholder: usize,
   pub update:      usize,
}

struct Closure<'ix> {
   maker:  Func<'ix>,
   slot:   isize,
   render: usize,
}

#[derive(Default)]
struct KnownNames<'ix>(Vec<(usize, &'ix str)>);

impl<'ix> KnownNames<'ix> {
   fn passed_in(ix: &'ix CodeMap<'_>, funcs: &[Func<'_>], text: [Option<Reg>; 2]) -> Self {
      let [Some(ptr), Some(len)] = text else {
         return Self::default();
      };
      let mut names = Vec::new();
      for func in funcs {
         names.extend(func.body().lines().filter_map(|line| {
            let callee = line.op().callee()?;
            let (Val::Addr(ptr), Val::Imm(len)) = (line.reg(ptr), line.reg(len)) else {
               return None;
            };
            let len = usize::try_from(len)
               .ok()
               .filter(|len| (1..0x400).contains(len))?;
            let name = std::str::from_utf8(ix.image.read(ptr, len)?).ok()?;
            Some((callee, name))
         }));
      }
      Self(names)
   }

   fn to(&self, callee: usize) -> Vec<&'ix str> {
      let passed = self.0.iter().filter(|&&(to, _)| to == callee);
      passed.map(|&(_, name)| name).settled()
   }
}

fn is_type(name: &str) -> bool {
   let (path, _) = name.split_once('<').unwrap_or((name, ""));
   let last = path.rsplit_once("::").map(|(_, last)| last);
   !path.contains(' ')
      && last.is_some_and(|last| last.starts_with(|c: char| c.is_ascii_uppercase()))
}

fn takes_most_types<'a, 'ix: 'a>(
   names: impl Iterator<Item = &'a KnownNames<'ix>>,
) -> Option<usize> {
   let mut counts = HashMap::<usize, usize>::new();
   for (callee, _) in names
      .flat_map(|names| &names.0)
      .filter(|(_, name)| is_type(name))
   {
      *counts.entry(*callee).or_default() += 1;
   }
   let most = counts
      .into_iter()
      .max_by_key(|&(callee, count)| (count, callee))?;
   Some(most.0)
}

fn closure_call(ix: &CodeMap<'_>, table: usize) -> Option<usize> {
   let [once, call] = [0x18, 0x20].map(|slot| ix.code_at(table + slot));
   ix.vtable(table)
      .filter(|closure| closure.size < 0x1000)
      .and(once)
      .and(call)
}

fn pushed(ix: &CodeMap<'_>, step: &Step) -> Option<Reg> {
   let insn = ix.x86(step)?;
   let reg = insn.op0_register();
   if insn.op0_kind() != OpKind::Register || !reg.is_gpr64() {
      return None;
   }
   Reg::try_from(reg.number()).ok()
}

fn closure_at<'ix>(ix: &'ix CodeMap<'ix>, maker: Func<'ix>, site: usize) -> Option<Closure<'ix>> {
   const OUTGOING: isize = 0x100;
   let body = maker.body();
   let call = body.line(body.find(site)?)?;
   let Val::Stack(top) = call.reg(ix.isa.sp()) else {
      return None;
   };
   let mut held = BTreeMap::<isize, Val>::new();
   for line in body.lines().take(call.at) {
      if let Some((Value::Reg(value), place)) = line.op().store()
         && place.size == 8
      {
         held.extend(line.on_stack(place).map(|slot| (slot, line.reg(value))));
      }
      if matches!(line.step.native, Native::X86(Mnemonic::Push))
         && let Val::Stack(above) = line.reg(ix.isa.sp())
      {
         let value = pushed(ix, line.step).map_or(Val::Unknown, |reg| line.reg(reg));
         held.insert(above - 8, value);
      }
   }
   held
      .range(top..top + OUTGOING)
      .rev()
      .find_map(|(&slot, &value)| {
         let Val::Addr(table) = value else {
            return None;
         };
         let render = closure_call(ix, table)?;
         Some(Closure {
            maker,
            slot: slot - top,
            render,
         })
      })
}

fn closures_for<'ix>(ix: &'ix CodeMap<'ix>, cached: &Func<'_>) -> Found<Vec<Closure<'ix>>> {
   let mut sites = ix.call_sites(cached.start);
   sites.sort_unstable();
   let mut closures = sites
      .into_iter()
      .filter_map(|site| closure_at(ix, ix.function(site)?, site))
      .collect::<Vec<_>>();
   let mut slots = BTreeMap::<isize, usize>::new();
   for closure in &closures {
      *slots.entry(closure.slot).or_default() += 1;
   }
   let (_, slot) = slots
      .into_iter()
      .map(|(slot, count)| (count, slot))
      .max()
      .ok_or_else(|| format!("{cached:?} is never passed a render closure"))?;
   closures.retain(|closure| closure.slot == slot);
   Ok(closures)
}

fn updated_in<'ix>(ix: &'ix CodeMap<'ix>, render: usize) -> KnownNames<'ix> {
   const WRAPPER: usize = 0x200;
   let text = [ix.isa.arg(2), ix.isa.arg(3)];
   let Ok(func) = ix.func(render) else {
      return KnownNames::default();
   };
   let direct = KnownNames::passed_in(ix, &[func], text);
   if !direct.0.is_empty() {
      return direct;
   }
   let wrappers = func
      .calls()
      .into_iter()
      .filter_map(|callee| ix.func(callee).ok())
      .filter(|callee| callee.size() < WRAPPER)
      .collect::<Vec<_>>();
   KnownNames::passed_in(ix, &wrappers, text)
}

pub fn views(ix: &CodeMap<'_>) -> Found<ViewList> {
   let cached = ix
      .literal(b"a cached view is entity-backed")
      .one("cached view helper")?;
   let closures = closures_for(ix, &cached)?;

   let text = [ix.isa.slot_arg(0), ix.isa.slot_arg(1)];
   let mut built = HashMap::<usize, [KnownNames<'_>; 2]>::new();
   let mut updated = HashMap::<usize, KnownNames<'_>>::new();
   for Closure { maker, render, .. } in &closures {
      built.entry(maker.start).or_insert_with(|| {
         let outer = maker.callers().into_iter().collect::<Vec<_>>();
         [&[*maker][..], &outer].map(|funcs| KnownNames::passed_in(ix, funcs, text))
      });
      updated
         .entry(*render)
         .or_insert_with(|| updated_in(ix, *render));
   }
   let placeholder =
      takes_most_types(built.values().flatten()).ok_or("no type name passed near the closures")?;
   let update = takes_most_types(updated.values()).ok_or("no type name updated in the closures")?;

   let (mut known, mut unnamed, mut checked) = (BTreeMap::new(), Vec::new(), 0);
   for Closure { maker, render, .. } in &closures {
      let names = built[&maker.start]
         .iter()
         .map(|passed| passed.to(placeholder))
         .find(|passed| !passed.is_empty())
         .unwrap_or_default();
      let [built] = names[..] else {
         unnamed.push(*render);
         continue;
      };
      let view = entity_of(built);
      let touched = updated[render].to(update);
      if let Some(view) = view.filter(|_| !touched.is_empty()) {
         if !touched.contains(&view) {
            return Err(format!(
               "render closure {render:#x} of {view} updates {touched:?}"
            ));
         }
         checked += 1;
      }
      known
         .entry(*render)
         .or_insert_with(BTreeMap::new)
         .insert(view.unwrap_or(built), view.is_some());
   }

   let mut entries = Vec::new();
   for (render, names) in known {
      match names.into_iter().lone() {
         Some((name, entity)) => {
            entries.push(ViewSpot {
               name: name.to_owned(),
               entity,
               render,
            });
         },
         None => unnamed.push(render),
      }
   }
   entries.sort_by(|one, other| one.name.cmp(&other.name));
   Ok(ViewList {
      helper: ViewHelper {
         func: cached.start,
         calls: ix.call_sites(cached.start).len(),
         placeholder,
         update,
      },
      named: entries,
      checked,
      unnamed,
   })
}

fn entity_of(name: &str) -> Option<&str> {
   name
      .strip_prefix("gpui::app::entity_map::Entity<")?
      .strip_suffix('>')
}
