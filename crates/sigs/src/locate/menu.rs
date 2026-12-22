#[cfg(desktop_locators)]
use std::collections::{
   HashMap,
   HashSet,
};

#[cfg(desktop_locators)] use phoenix_hook::image::Image;

use crate::{
   Found,
   index::{
      Index,
      Op,
      Reg,
      Step,
      Value,
   },
};
#[cfg(desktop_locators)]
use crate::{
   index::{
      Func,
      flow::{
         self,
         Regs,
         Val,
      },
   },
   layout,
   locate::{
      arg_offset,
      clears,
      copies,
      regs_of,
      seeded_steps,
   },
   one,
   only,
};

#[derive(
   Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct SubmenuLayout {
   pub tag:        u64,
   pub builder:    usize,
   pub kind:       usize,
   pub kind_value: u64,
   pub props:      usize,
   pub props_size: usize,
}

const HEAD: usize = 40;
#[cfg(desktop_locators)]
const ITEM_MIN: usize = 0x100;
const KNOWN_SUBMENU: &[u8] = b"DESKTOP_ADD_TO_FRIEND_GROUP";

pub fn submenu(ix: &Index<'_>) -> Found<SubmenuLayout> {
   let sp = ix.isa.sp();
   let len = ix.isa.arg(2).ok_or("ISA has no arg2 register")?;
   let found = ix
      .heads(HEAD, |head| shape(head, sp, |_| Some(0)).is_some())
      .iter()
      .filter_map(|func| {
         shape(&func.head(HEAD), sp, |target| {
            ix.outlined(target, 4)?.iter().find_map(|step| {
               match step.op {
                  Op::Imm { reg, value } if reg == len => Some(value),
                  _ => None,
               }
            })
         })
         .map(|layout| (layout, func.start))
      })
      .collect::<Vec<_>>();
   let mut layouts = found.iter().map(|&(layout, _)| layout).collect::<Vec<_>>();
   layouts.sort_unstable();
   layouts.dedup();
   if layouts.len() > 1 {
      let known = ix
         .text(KNOWN_SUBMENU)
         .into_iter()
         .flat_map(|key| {
            ix.flat_loaders(key..key + 1)
               .iter()
               .copied()
               .collect::<Vec<_>>()
         })
         .flat_map(|menu| menu.calls())
         .collect::<Vec<_>>();
      let mut named = found
         .iter()
         .filter(|(_, func)| known.contains(func))
         .map(|&(layout, _)| layout)
         .collect::<Vec<_>>();
      named.sort_unstable();
      named.dedup();
      if !named.is_empty() {
         layouts = named;
      }
   }
   match layouts.as_slice() {
      [layout] => Ok(*layout),
      [] => Err("no MenuItem::submenu constructor".to_owned()),
      layouts => {
         Err(format!(
            "MenuItem::submenu constructors disagree: {layouts:x?}"
         ))
      },
   }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Word {
   Imm(u64),
   Addr,
   Other,
}

struct Stored {
   step:   usize,
   base:   Reg,
   offset: isize,
   word:   Word,
}

type Field = (usize, Reg, isize);

const fn imm(op: Op) -> Option<u64> {
   match op {
      Op::Imm { value, .. } => Some(value),
      _ => None,
   }
}

fn trace(head: &[Step]) -> (Vec<Stored>, Vec<Field>) {
   let mut regs = [Word::Other; 32];
   let mut fields: Vec<Field> = Vec::new();
   let mut stores = Vec::new();
   for (index, step) in head.iter().enumerate() {
      let word = |value: Value| {
         match value {
            Value::Imm(imm) => Word::Imm(imm),
            Value::Reg(reg) => regs.get(usize::from(reg)).copied().unwrap_or(Word::Other),
         }
      };
      match step.op {
         Op::Store {
            value,
            base,
            offset,
            size: 8,
         } => {
            stores.push(Stored {
               step: index,
               base,
               offset,
               word: word(value),
            });
         },
         Op::StorePair {
            values,
            base,
            offset,
            size: 8,
         } => {
            for (at, reg) in [offset, offset + 8].into_iter().zip(values) {
               stores.push(Stored {
                  step: index,
                  base,
                  offset: at,
                  word: word(Value::Reg(reg)),
               });
            }
         },
         _ => {},
      }
      for (reg, slot) in regs.iter_mut().enumerate() {
         if step.writes & (1 << reg) != 0 {
            *slot = Word::Other;
         }
      }
      match step.op {
         Op::Imm { reg, value } => {
            if let Some(slot) = regs.get_mut(usize::from(reg)) {
               *slot = Word::Imm(value);
            }
         },
         Op::Addr { reg, .. } => {
            if let Some(slot) = regs.get_mut(usize::from(reg)) {
               *slot = Word::Addr;
            }
         },
         Op::Offset { base, offset, .. } => fields.push((index, base, offset)),
         _ => {},
      }
   }
   (stores, fields)
}

fn shape(head: &[Step], sp: Reg, copied: impl Fn(usize) -> Option<u64>) -> Option<SubmenuLayout> {
   let (stores, fields) = trace(head);
   let small = |word| matches!(word, Word::Imm(imm) if imm < 0x10);
   let at = |base, offset| {
      stores
         .iter()
         .find(|store| store.base == base && store.offset == offset)
         .map(|store| store.word)
   };
   let tag = stores
      .iter()
      .find(|store| store.offset == 0 && store.base != sp && small(store.word))?;
   let base = tag.base;
   let builder = stores.iter().find(|store| {
      store.base == base
         && store.offset > 0
         && store.word == Word::Other
         && at(base, store.offset + 8) == Some(Word::Addr)
   })?;
   let kind = stores
      .iter()
      .find(|store| store.base == base && store.offset > builder.offset + 8 && small(store.word))?;
   let &(field, _, props) = fields.iter().find(|&&(step, field_base, offset)| {
      step < tag.step && field_base == base && offset > kind.offset
   })?;
   let size = head.get(field + 1..tag.step)?.iter().find_map(|step| {
      match step.op {
         Op::Call(target) | Op::Jump(target) => Some(copied(target)),
         op => imm(op).map(Some),
      }
   })?;
   let word = |word| {
      match word {
         Word::Imm(imm) => Some(imm),
         Word::Addr | Word::Other => None,
      }
   };
   Some(SubmenuLayout {
      tag:        word(tag.word)?,
      builder:    usize::try_from(builder.offset).ok()?,
      kind:       usize::try_from(kind.offset).ok()?,
      kind_value: word(kind.word)?,
      props:      usize::try_from(props).ok()?,
      props_size: usize::try_from(size?).ok()?,
   })
}

#[cfg(desktop_locators)]
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct MenuLayout {
   pub size:         usize,
   pub props:        usize,
   pub props_size:   usize,
   pub action_tag:   u64,
   pub on_click:     usize,
   pub on_click_tag: usize,
}

#[cfg(desktop_locators)]
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct MessageMenu {
   pub build_fn:               usize,
   pub message:                usize,
   pub message_id_offset:      usize,
   pub channel_id_offset:      usize,
   pub message_channel_offset: usize,
   pub props_new:              usize,
   pub with_id:                usize,
   pub with_icon:              usize,
   pub with_color:             Option<usize>,
   pub vec_push:               usize,
   pub separator_tag:          Option<u64>,
   pub layout:                 MenuLayout,
}

#[cfg(desktop_locators)]
fn most_common(values: impl IntoIterator<Item = usize>, least: usize) -> Option<usize> {
   let mut counts = HashMap::<usize, usize>::new();
   for value in values {
      *counts.entry(value).or_default() += 1;
   }
   counts
      .into_iter()
      .filter(|&(_, count)| count >= least)
      .max_by_key(|&(value, count)| (count, std::cmp::Reverse(value)))
      .map(|(value, _)| value)
}

#[cfg(desktop_locators)]
fn constant(ix: &Index<'_>, regs: &Regs, value: Value) -> Option<u64> {
   match value {
      Value::Imm(imm) => Some(imm),
      Value::Reg(reg) if Some(reg) == ix.isa.zero() => Some(0),
      Value::Reg(reg) => {
         match regs[usize::from(reg)] {
            Val::Imm(imm) => Some(imm),
            _ => None,
         }
      },
   }
}

#[cfg(desktop_locators)]
fn stored_words(ix: &Index<'_>, step: &Step) -> Vec<(Reg, isize, Value)> {
   match step.op {
      Op::Store {
         value,
         base,
         offset,
         size: 8,
      } => vec![(base, offset, value)],
      Op::StorePair {
         values: [first, second],
         base,
         offset,
         size: 8,
      } => {
         vec![
            (base, offset, Value::Reg(first)),
            (base, offset + 8, Value::Reg(second)),
         ]
      },
      _ => {
         clears(ix, step)
            .filter(|&(.., size)| size == 8)
            .map_or_else(Vec::new, |(base, offset, _)| {
               vec![(base, offset, Value::Imm(0))]
            })
      },
   }
}

#[cfg(desktop_locators)]
fn action_core(ix: &Index<'_>, core: &Func<'_>) -> Option<(usize, MenuLayout)> {
   let slot = ix.isa.slot()?;
   let steps = seeded_steps(ix, core.flat_steps(), &[(slot, 0)]);
   let regs = regs_of(ix, &steps);
   let props_new = steps.iter().enumerate().find_map(|(at, step)| {
      match (step.op, regs[at][usize::from(slot)]) {
         (Op::Call(callee), value @ Val::Stack(_)) if arg_offset(value).is_none() => Some(callee),
         _ => None,
      }
   })?;
   let (props, props_size) = copies(ix, &steps, &regs).into_iter().find_map(|copy| {
      let props = arg_offset(copy.dest).filter(|&props| props > 0)?;
      Some((usize::try_from(props).ok()?, copy.len))
   })?;
   let mut words = Vec::new();
   for (at, step) in steps.iter().enumerate() {
      for (base, offset, value) in stored_words(ix, step) {
         if let Some(into) = arg_offset(regs[at][usize::from(base)]) {
            words.push((at, into + offset, value));
         }
      }
   }
   let word = |field: isize| words.iter().find(|&&(_, at, _)| at == field);
   let &(tag_at, _, tag) = word(0)?;
   let action_tag = constant(ix, &regs[tag_at], tag).filter(|&tag| tag < 0x10)?;
   let on_click = words.iter().find_map(|&(_, field, value)| {
      let Value::Reg(_) = value else {
         return None;
      };
      let &(vtable_at, _, vtable) = word(field + 8)?;
      let Value::Reg(vtable) = vtable else {
         return None;
      };
      let &(zero_at, _, zero) = word(field - 8)?;
      let handler = field >= 0x10
         && matches!(regs[vtable_at][usize::from(vtable)], Val::Addr(_))
         && constant(ix, &regs[zero_at], zero) == Some(0);
      handler.then_some(field)
   })?;
   let on_click = usize::try_from(on_click).ok()?;
   (on_click + 16 <= props).then_some((props_new, MenuLayout {
      size: 0,
      props,
      props_size,
      action_tag,
      on_click,
      on_click_tag: on_click - 8,
   }))
}

#[cfg(desktop_locators)]
fn separator_tag(ix: &Index<'_>, vec_push: &Func<'_>, layout: &MenuLayout) -> Option<u64> {
   const BEFORE: usize = 12;
   let item = ix.isa.arg(1)?;
   let mut tags = Vec::new();
   for caller in vec_push.flat_callers() {
      let steps = caller.flat_steps();
      for (at, step) in steps.iter().enumerate() {
         if step.op != Op::Call(vec_push.start) {
            continue;
         }
         let window = &steps[at.saturating_sub(BEFORE)..=at];
         let regs = regs_of(ix, window);
         let Some(Val::Stack(slot)) = regs.last().map(|regs| regs[usize::from(item)]) else {
            continue;
         };
         tags.extend(lone_tag(ix, window, &regs, slot, layout));
      }
   }
   if tags.is_empty() {
      tags = inlined_separators(ix, vec_push, layout);
   }
   tags.sort_unstable();
   tags.dedup();
   match tags[..] {
      [tag] => Some(tag),
      _ => None,
   }
}

#[cfg(desktop_locators)]
fn lone_tag(
   ix: &Index<'_>,
   window: &[Step],
   regs: &[Regs],
   slot: isize,
   layout: &MenuLayout,
) -> Option<u64> {
   let size = isize::try_from(layout.size).unwrap_or(isize::MAX);
   let stores = window
      .iter()
      .enumerate()
      .filter_map(|(index, step)| {
         let (base, offset, size_of, value) = match step.op {
            Op::Store {
               value,
               base,
               offset,
               size,
            } => (base, offset, size, value),
            Op::StorePair {
               values: [first, _],
               base,
               offset,
               size,
            } => (base, offset, size * 2, Value::Reg(first)),
            _ => return None,
         };
         let Val::Stack(from) = regs[index][usize::from(base)] else {
            return None;
         };
         let field = from + offset - slot;
         (0..size)
            .contains(&field)
            .then_some((index, field, size_of, value))
      })
      .collect::<Vec<_>>();
   let [(index, 0, 8, value)] = stores[..] else {
      return None;
   };
   constant(ix, &regs[index], value).filter(|&tag| tag < 0x10 && tag != layout.action_tag)
}

#[cfg(desktop_locators)]
fn inlined_separators(ix: &Index<'_>, vec_push: &Func<'_>, layout: &MenuLayout) -> Vec<u64> {
   const BEFORE: usize = 12;
   let Some(&(_, Some(grow))) = all_calls(&until_return(vec_push)).first() else {
      return Vec::new();
   };
   if !grows(ix, grow, layout.size) {
      return Vec::new();
   }
   let Ok(grow) = ix.func(grow) else {
      return Vec::new();
   };
   let mut tags = Vec::new();
   for caller in grow.flat_callers() {
      let steps = caller.flat_steps();
      let regs = regs_of(ix, &steps);
      let copied = copies(ix, &steps, &regs);
      let calls = all_calls(&steps);
      for (index, pair) in calls.windows(2).enumerate() {
         let [(at, callee), (copy, _)] = [pair[0], pair[1]];
         if callee != Some(grow.start) {
            continue;
         }
         let Some(slot) = copied.iter().find_map(|made| {
            match made.src {
               Val::Stack(slot) if made.step == copy && made.len == layout.size => Some(slot),
               _ => None,
            }
         }) else {
            continue;
         };
         let before = index
            .checked_sub(1)
            .map_or(0, |index| calls[index].0 + 1)
            .max(at.saturating_sub(BEFORE));
         tags.extend(lone_tag(
            ix,
            &steps[before..at],
            &regs[before..at],
            slot,
            layout,
         ));
      }
   }
   if let Ok(submenu) = submenu(ix) {
      tags.retain(|&tag| tag != submenu.tag);
   }
   tags
}

#[cfg(desktop_locators)]
pub fn message_context_menu(ix: &Index<'_>) -> Found<MessageMenu> {
   let sites = ix
      .text(b"MessageContextMenu")
      .into_iter()
      .flat_map(|hit| ix.loads_of(hit..hit + 1))
      .map(|(site, _)| site)
      .collect::<Vec<_>>();
   let mut builders = sites
      .iter()
      .filter_map(|&site| ix.function(site))
      .map(|func| func.start)
      .collect::<Vec<_>>();
   builders.sort_unstable();
   builders.dedup();
   let menus = builders
      .iter()
      .filter_map(|&build| menu_from(ix, ix.func(build).ok()?).ok())
      .collect::<Vec<_>>();
   match <[MessageMenu; 1]>::try_from(menus) {
      Ok([menu]) => Ok(menu),
      Err(menus) if menus.is_empty() => {
         let biggest = builders
            .iter()
            .filter_map(|&build| ix.func(build).ok())
            .max_by_key(Func::size)
            .ok_or("MessageContextMenu builder not found")?;
         menu_from(ix, biggest)
      },
      Err(menus) => {
         Err(format!(
            "{} MessageContextMenu builders decode",
            menus.len()
         ))
      },
   }
}

#[cfg(desktop_locators)]
#[expect(clippy::too_many_lines, reason = "one pass per located part")]
fn menu_from(ix: &Index<'_>, build: Func<'_>) -> Found<MessageMenu> {
   const HEAD: usize = 64;
   const SMALL: usize = 0x400;
   const DEPTH: usize = 3;
   let input = ix.isa.slot_arg(0).ok_or("ISA has no input register")?;
   let first = ix.isa.arg(0).ok_or("ISA has no argument registers")?;
   let (Some(value), Some(len)) = (ix.isa.slot_arg(1), ix.isa.slot_arg(2)) else {
      return Err("ISA has no setter argument registers".to_owned());
   };
   let steps = build.flat_steps();

   let head = &steps[..steps.len().min(HEAD)];
   let mut message = None;
   let mut cloned = None;
   let mut loaded = Vec::new();
   let mut index = 0;
   flow::follow(ix.isa, head, input, |step, holds| {
      let at = index;
      index += 1;
      let fields = 0x20..0x400;
      match step.op {
         Op::Offset { reg, base, offset }
            if reg == first && holds(base) && fields.contains(&offset) && message.is_none() =>
         {
            cloned = head[at + 1..]
               .iter()
               .take(3)
               .position(flow::calls)
               .map(|call| at + 1 + call);
            message = cloned.map(|_| offset);
         },
         Op::Load {
            base,
            offset,
            size: 8,
            ..
         } if holds(base) && fields.contains(&offset) => loaded.push(offset),
         Op::LoadPair {
            base,
            offset,
            size: 8,
            ..
         } if holds(base) && fields.contains(&offset) => loaded.extend([offset, offset + 8]),
         _ => {},
      }
   });
   let boxed = message
      .is_none()
      .then(|| boxed_message(ix, &steps, head.len(), input))
      .flatten();
   if let Some((field, copied, _)) = boxed {
      message = Some(field);
      cloned = Some(copied);
   }
   let message = message.ok_or("MessageContextMenu message field not found")?;
   let channel_id_offset = loaded
      .iter()
      .find_map(|&offset| {
         loaded
            .iter()
            .find(|&&other| other.abs_diff(offset) == 8)
            .map(|&other| other.min(offset))
      })
      .ok_or("MessageContextMenu id loads not found")?;

   let cloned = cloned.ok_or("MessageContextMenu message clone not found")?;
   let message_channel_offset = message_channel_offset(
      ix,
      &steps[cloned + 1..],
      boxed.map_or(ix.isa.ret(), |(.., held)| held),
   )
      .ok_or("MessageContextMenu channel_id offset not found")?;

   let regs = regs_of(ix, &steps);
   let calls = call_steps(&steps);
   let id_calls = calls.iter().filter_map(|&(at, callee)| {
      let named = matches!(regs[at][usize::from(value)], Val::Addr(_))
         && matches!(regs[at][usize::from(len)], Val::Imm(1..64));
      named.then_some(callee)
   });
   let with_id = most_common(id_calls, 3).ok_or("MenuItem::with_id not found")?;
   let stores_icon = |callee: usize| {
      ix.func(callee).is_ok_and(|func| {
         func.flat_steps().iter().take(8).any(|step| {
            matches!(step.op, Op::Store {
               value: Value::Reg(stored),
               size: 2,
               ..
            } if stored == value)
         }) || stores_half(ix, &func, value)
      })
   };
   let icon_calls = calls.iter().filter_map(|&(at, callee)| {
      matches!(regs[at][usize::from(value)], Val::Imm(_)).then_some(callee)
   });
   let mut icon_targets = icon_calls.collect::<Vec<_>>();
   icon_targets.retain(|&callee| stores_icon(callee));
   let with_icon = most_common(icon_targets, 2).ok_or("MenuItem::with_icon not found")?;
   let after_icon = calls
      .windows(2)
      .filter_map(|pair| (pair[0].1 == with_icon).then_some(pair[1].1));
   let vec_push = most_common(after_icon, 3)
      .filter(|&callee| ix.func(callee).is_ok_and(|push| copies_item(ix, &push)))
      .or_else(|| inlined_push(ix, &steps, &regs, Some(with_icon), 3).map(|(push, _)| push))
      .ok_or("Vec<MenuItem>::push not found")?;
   let push = ix.func(vec_push)?;
   let push_steps = push.flat_steps();
   let size = copies(ix, &push_steps, &regs_of(ix, &push_steps))
      .iter()
      .find(|copy| copy.len >= ITEM_MIN)
      .map(|copy| copy.len)
      .ok_or("Vec<MenuItem>::push copy not found")?;

   let with_color = with_color(
      ix,
      &build,
      &calls,
      &regs,
      [with_icon, with_id, vec_push],
      value,
   );

   let mut decoded = Vec::new();
   let mut seen = HashSet::new();
   let mut frontier = calls.iter().map(|&(_, callee)| callee).collect::<Vec<_>>();
   for _ in 0..DEPTH {
      let mut next = Vec::new();
      for callee in frontier {
         let Some(func) = ix
            .func(callee)
            .ok()
            .filter(|func| func.size() <= SMALL && seen.insert(func.start))
         else {
            continue;
         };
         match action_core(ix, &func) {
            Some(core) => decoded.push(core),
            None => next.extend(func.calls()),
         }
      }
      frontier = next;
   }
   let key = |(props_new, core): &(usize, MenuLayout)| {
      (
         *props_new,
         core.props,
         core.props_size,
         core.action_tag,
         core.on_click,
      )
   };
   let mut votes = HashMap::<_, usize>::new();
   for found in &decoded {
      *votes.entry(key(found)).or_default() += 1;
   }
   let winner = votes
      .iter()
      .max_by_key(|&(_, &count)| count)
      .filter(|&(_, &count)| count >= 2 && 2 * count > decoded.len())
      .map(|(&winner, _)| winner)
      .ok_or_else(|| {
         format!(
            "{} MenuItem::new cores decode, no majority agrees",
            decoded.len()
         )
      })?;
   let &(props_new, core) = decoded
      .iter()
      .find(|found| key(found) == winner)
      .ok_or("no MenuItem::new core won")?;
   let layout = MenuLayout { size, ..core };
   let overflows = layout
      .props
      .checked_add(layout.props_size)
      .is_none_or(|end| end > layout.size);
   if overflows || layout.size > layout::SCRATCH_CAP {
      return Err(format!("MenuItem layout doesn't fit: {layout:x?}"));
   }
   Ok(MessageMenu {
      build_fn: build.start,
      message: usize::try_from(message).map_err(|err| err.to_string())?,
      message_id_offset: usize::try_from(channel_id_offset + 8).map_err(|err| err.to_string())?,
      channel_id_offset: usize::try_from(channel_id_offset).map_err(|err| err.to_string())?,
      message_channel_offset: usize::try_from(message_channel_offset)
         .map_err(|err| err.to_string())?,
      props_new,
      with_id,
      with_icon,
      with_color,
      vec_push,
      separator_tag: separator_tag(ix, &push, &layout),
      layout,
   })
}

#[cfg(desktop_locators)]
fn stores_half(ix: &Index<'_>, func: &Func<'_>, value: Reg) -> bool {
   const REACH: usize = 24;
   let steps = func.flat_steps();
   let untouched = steps
      .iter()
      .take(REACH)
      .take_while(|step| !flow::calls(step) && step.writes & 1 << value == 0);
   if !matches!(ix.isa, crate::index::Isa::X86_64 { .. }) {
      return untouched.into_iter().any(|step| {
         matches!(step.op, Op::Store {
            value: Value::Reg(stored),
            size: 2,
            ..
         } if stored == value)
      });
   }
   untouched
      .filter_map(|step| super::rows::decode(ix, step))
      .any(|insn| {
         insn.mnemonic() == iced_x86::Mnemonic::Mov
            && insn.op0_kind() == iced_x86::OpKind::Memory
            && insn.op1_kind() == iced_x86::OpKind::Register
            && insn.op1_register().size() == 2
            && Reg::try_from(insn.op1_register().number()).ok() == Some(value)
      })
}

#[cfg(desktop_locators)]
fn copies_item(ix: &Index<'_>, push: &Func<'_>) -> bool {
   let steps = push.flat_steps();
   copies(ix, &steps, &regs_of(ix, &steps))
      .iter()
      .any(|copy| copy.len >= ITEM_MIN)
}

#[cfg(desktop_locators)]
fn inlined_push(
   ix: &Index<'_>,
   steps: &[Step],
   regs: &[Regs],
   after: Option<usize>,
   least: usize,
) -> Option<(usize, usize)> {
   const PUSH_MAX: usize = 0x80;
   let calls = all_calls(steps);
   let copied = copies(ix, steps, regs);
   let grown = calls
      .windows(2)
      .enumerate()
      .filter_map(|(index, pair)| {
         let &[(_, Some(grow)), (copy, _)] = pair else {
            return None;
         };
         let copy = copied
            .iter()
            .find(|made| made.step == copy && made.len >= ITEM_MIN)?;
         let before = index.checked_sub(1).and_then(|index| calls[index].1);
         (after.is_none_or(|after| before == Some(after)) && !matches!(copy.dest, Val::Stack(_)))
            .then_some((grow, copy.len))
      })
      .filter(|&(grow, len)| grows(ix, grow, len))
      .collect::<Vec<_>>();
   let grow = most_common(grown.iter().map(|&(grow, _)| grow), least)?;
   let len = grown
      .iter()
      .find_map(|&(callee, len)| (callee == grow).then_some(len))?;
   let mut pushes = ix
      .func(grow)
      .ok()?
      .flat_callers()
      .iter()
      .filter(|func| func.size() <= PUSH_MAX)
      .filter(|func| {
         let steps = until_return(func);
         let made = copies(ix, &steps, &regs_of(ix, &steps));
         let calls = all_calls(&steps);
         matches!(made[..], [copy] if copy.len == len && !matches!(copy.src, Val::Stack(_)))
            && calls
               .first()
               .is_some_and(|&(at, callee)| callee == Some(grow) && at < made[0].step)
            && calls
               .iter()
               .all(|&(at, callee)| callee == Some(grow) || at == made[0].step)
      })
      .map(|func| func.start)
      .collect::<Vec<_>>();
   if pushes.is_empty() {
      pushes = optional_pushes(ix, len);
   }
   let &first = pushes.first()?;
   pushes
      .iter()
      .all(|&push| super::rows::same_body(ix, first, push))
      .then_some((first, len))
}

#[cfg(desktop_locators)]
fn optional_pushes(ix: &Index<'_>, len: usize) -> Vec<usize> {
   use iced_x86::{
      Mnemonic,
      OpKind,
   };
   const HEAD: usize = 40;
   const PUSH_MAX: usize = 0xC0;
   let (Some(item), Some(bytes)) = (ix.isa.arg(1), ix.isa.arg(2)) else {
      return Vec::new();
   };
   let rest = (len - 8) as u64;
   ix.heads(HEAD, |head| {
      head.iter().any(|step| {
         step.op
            == Op::Imm {
               reg:   bytes,
               value: rest,
            }
      })
   })
   .iter()
   .filter(|func| func.size() <= PUSH_MAX)
   .filter(|func| {
      let steps = until_return(func);
      let calls = all_calls(&steps);
      let [(reserve, _), (copy, _)] = calls[..] else {
         return false;
      };
      let made = copies(ix, &steps, &regs_of(ix, &steps));
      let Some(code) = steps
         .iter()
         .map(|step| super::rows::decode(ix, step))
         .collect::<Option<Vec<_>>>()
      else {
         return false;
      };
      let tag = steps[..reserve]
         .iter()
         .any(|step| matches!(step.op, Op::Load { base, offset: 0, size: 8, .. } if base == item));
      let absent = code[..reserve].iter().any(|insn| {
         insn.mnemonic() == Mnemonic::Cmp
            && insn.op1_kind() == OpKind::Immediate8to64
            && insn.immediate(1).cast_signed() == -2
      });
      let strides = code[reserve..copy].iter().any(|insn| {
         insn.mnemonic() == Mnemonic::Imul
            && insn.op_count() == 3
            && insn.immediate(2) == len as u64
      });
      let tagged = steps[reserve..copy].iter().any(|step| {
         matches!(step.op, Op::Store {
            value: Value::Reg(_),
            offset: -8,
            size: 8,
            ..
         })
      });
      matches!(made[..], [made] if made.step == copy && made.len == len - 8)
         && tag
         && absent
         && strides
         && tagged
   })
   .map(|func| func.start)
   .collect()
}

#[cfg(desktop_locators)]
fn grows(ix: &Index<'_>, func: usize, len: usize) -> bool {
   const GROW_MAX: usize = 0x80;
   ix.func(func).is_ok_and(|func| {
      func.size() <= GROW_MAX
         && func.flat_steps().iter().any(|step| {
            match step.op {
               Op::Imm { value, .. }
               | Op::Store {
                  value: Value::Imm(value),
                  ..
               } => usize::try_from(value).is_ok_and(|value| value == len),
               _ => false,
            }
         })
   })
}

#[cfg(desktop_locators)]
fn with_color(
   ix: &Index<'_>,
   build: &Func<'_>,
   calls: &[(usize, usize)],
   regs: &[Regs],
   [with_icon, with_id, vec_push]: [usize; 3],
   value: Reg,
) -> Option<usize> {
   const SETTER: usize = 0x80;
   const AFTER: usize = 2;
   let mut setters = HashMap::<usize, bool>::new();
   let mut scan = |calls: &[(usize, usize)], regs: &[Regs]| {
      for (index, &(_, callee)) in calls.iter().enumerate() {
         if callee != with_icon {
            continue;
         }
         for &(at, setter) in calls.iter().skip(index + 1).take(AFTER) {
            if [with_icon, with_id, vec_push].contains(&setter) {
               break;
            }
            if !ix.func(setter).is_ok_and(|func| func.size() <= SETTER) {
               continue;
            }
            let danger = regs[at][usize::from(value)] == Val::Imm(2);
            *setters.entry(setter).or_insert(true) &= danger;
         }
      }
   };
   scan(calls, regs);
   let mut helpers = calls
      .iter()
      .map(|&(_, callee)| callee)
      .filter(|&callee| callee != build.start)
      .collect::<Vec<_>>();
   helpers.sort_unstable();
   helpers.dedup();
   for helper in helpers {
      let Ok(func) = ix.func(helper) else {
         continue;
      };
      if !func.calls().contains(&with_icon) {
         continue;
      }
      let steps = func.flat_steps();
      let regs = regs_of(ix, &steps);
      scan(&call_steps(&steps), &regs);
   }
   match setters
      .into_iter()
      .filter_map(|(setter, danger)| danger.then_some(setter))
      .collect::<Vec<_>>()[..]
   {
      [only] => Some(only),
      [] => danger_setter(ix, [with_icon, with_id, vec_push], value),
      _ => None,
   }
}

#[cfg(desktop_locators)]
fn danger_setter(
   ix: &Index<'_>,
   [with_icon, with_id, vec_push]: [usize; 3],
   value: Reg,
) -> Option<usize> {
   const SETTER: usize = 0x80;
   const LEAST: usize = 2;
   let mut sites = HashMap::<usize, usize>::new();
   for caller in ix.func(with_icon).ok()?.callers().iter() {
      let steps = caller.flat_steps();
      let regs = regs_of(ix, &steps);
      for pair in call_steps(&steps).windows(2) {
         let [(_, icon), (at, setter)] = [pair[0], pair[1]];
         if icon == with_icon
            && ![with_icon, with_id, vec_push].contains(&setter)
            && regs[at][usize::from(value)] == Val::Imm(2)
            && ix.func(setter).is_ok_and(|func| func.size() <= SETTER)
         {
            *sites.entry(setter).or_default() += 1;
         }
      }
   }
   match sites.into_iter().collect::<Vec<_>>()[..] {
      [(setter, count)] if count >= LEAST => Some(setter),
      _ => None,
   }
}

#[cfg(desktop_locators)]
fn until_return(func: &Func<'_>) -> Vec<Step> {
   let mut steps = func.flat_steps();
   if let Some(end) = steps.iter().position(|step| step.op == Op::Ret) {
      steps.truncate(end);
   }
   steps
}

#[cfg(desktop_locators)]
fn all_calls(steps: &[Step]) -> Vec<(usize, Option<usize>)> {
   steps
      .iter()
      .enumerate()
      .filter(|(_, step)| flow::calls(step))
      .map(|(at, step)| {
         match step.op {
            Op::Call(callee) => (at, Some(callee)),
            _ => (at, None),
         }
      })
      .collect()
}

#[cfg(desktop_locators)]
fn call_steps(steps: &[Step]) -> Vec<(usize, usize)> {
   steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         match step.op {
            Op::Call(callee) => Some((at, callee)),
            _ => None,
         }
      })
      .collect()
}

#[cfg(desktop_locators)]
fn boxed_message(
   ix: &Index<'_>,
   steps: &[Step],
   head: usize,
   input: Reg,
) -> Option<(isize, usize, Reg)> {
   const CALL: usize = 4;
   const COPY: usize = 12;
   let (slot, dest) = (ix.isa.slot()?, ix.isa.arg(0)?);
   let regs = regs_of(ix, steps);
   let mut cloned = Vec::new();
   let mut index = 0;
   flow::follow(ix.isa, &steps[..head], input, |step, holds| {
      let at = index;
      index += 1;
      let Op::Load {
         reg,
         base,
         offset,
         size: 8,
      } = step.op
      else {
         return;
      };
      if reg != input || !holds(base) || !(0x20..0x400).contains(&offset) {
         return;
      }
      let call = steps[at + 1..]
         .iter()
         .take(CALL)
         .position(flow::calls)
         .map(|call| at + 1 + call);
      if let Some(call) = call
         && let Val::Stack(into) = regs[call][usize::from(slot)]
      {
         cloned.push((offset, call, into));
      }
   });
   let copies = copies(ix, steps, &regs);
   cloned.into_iter().find_map(|(offset, call, into)| {
      let copy = copies.iter().find(|copy| {
         (call + 1..call + COPY).contains(&copy.step)
            && copy.src == Val::Stack(into)
            && !matches!(copy.dest, Val::Stack(_))
      })?;
      let held = steps[call + 1..copy.step].iter().rev().find_map(|step| {
         match step.op {
            Op::Move { dst, src } if dst == dest => Some(src),
            _ => None,
         }
      })?;
      Some((offset, copy.step, held))
   })
}

#[cfg(desktop_locators)]
fn message_channel_offset(ix: &Index<'_>, after: &[Step], boxed: Reg) -> Option<isize> {
   let mut passed = Vec::new();
   flow::follow(ix.isa, after, boxed, |step, holds| {
      if let Op::Call(callee) = step.op {
         passed.extend(holding_args(ix, holds).into_iter().map(|arg| (callee, arg)));
      }
   });
   passed
      .into_iter()
      .find_map(|(callee, arg)| channel_lookup(ix, callee, arg, 2))
}

#[cfg(desktop_locators)]
fn holding_args(ix: &Index<'_>, holds: &dyn Fn(Reg) -> bool) -> Vec<Reg> {
   (0..4)
      .filter_map(|index| ix.isa.arg(index))
      .filter(|&arg| holds(arg))
      .collect()
}

#[cfg(desktop_locators)]
fn channel_lookup(ix: &Index<'_>, func: usize, entry: Reg, depth: usize) -> Option<isize> {
   const CHECK: usize = 32;
   let second = ix.isa.arg(1)?;
   let mut head = ix.func(func).ok()?.flat_steps();
   head.truncate(CHECK);
   let passed_on = |at: usize| {
      head[at + 1..]
         .iter()
         .take(3)
         .take_while(|step| step.writes & 1 << second == 0 || flow::calls(step))
         .any(flow::calls)
   };
   let handed_on = |at: usize, reg: Reg| {
      head[at + 1..]
         .iter()
         .take(3)
         .take_while(|step| step.writes & 1 << reg == 0 && !flow::calls(step))
         .position(|step| {
            step.op
               == Op::Move {
                  dst: second,
                  src: reg,
               }
         })
         .is_some_and(|moved| passed_on(at + 1 + moved))
   };
   let mut found = None;
   let mut deeper = Vec::new();
   let mut index = 0;
   flow::follow(ix.isa, &head, entry, |step, holds| {
      let at = index;
      index += 1;
      match step.op {
         Op::Offset { reg, base, offset }
            if found.is_none()
               && base != ix.isa.sp()
               && holds(base)
               && (0x100..=0x300).contains(&offset)
               && (if reg == second {
                  passed_on(at)
               } else {
                  handed_on(at, reg)
               }) =>
         {
            found = Some(offset);
         },
         Op::Call(callee) => {
            deeper.extend(holding_args(ix, holds).into_iter().map(|arg| (callee, arg)));
         },
         _ => {},
      }
   });
   found.or_else(|| {
      (depth > 1)
         .then(|| {
            deeper
               .into_iter()
               .find_map(|(callee, arg)| channel_lookup(ix, callee, arg, depth - 1))
         })
         .flatten()
   })
}

#[cfg(desktop_locators)]
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct TargetMenu {
   pub build: usize,
   pub rows:  usize,
   pub id_arg: usize,
   pub items: Option<ItemMenu>,
}

#[cfg(desktop_locators)]
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ItemMenu {
   pub size:   usize,
   pub push:   usize,
   pub new:    usize,
   pub text:   usize,
   pub select: usize,
   pub action_tag: u64,
}

#[cfg(desktop_locators)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TargetMenus {
   pub user:    Found<TargetMenu>,
   pub channel: Found<TargetMenu>,
   pub guild:   Found<TargetMenu>,
}

#[cfg(desktop_locators)]
fn builder_of(ix: &Index<'_>, what: &str, ids: &[&[u8]]) -> Found<usize> {
   let loaders = |needle: &[u8]| {
      let mut found = ix
         .text(needle)
         .into_iter()
         .flat_map(|hit| ix.loads_of(hit..hit + 1))
         .filter_map(|(site, _)| ix.function(site))
         .map(|func| func.start)
         .collect::<Vec<_>>();
      found.sort_unstable();
      found.dedup();
      found
   };
   let (first, rest) = ids.split_first().ok_or("no ids to look for")?;
   let mut found = loaders(first);
   for needle in rest {
      let also = loaders(needle);
      found.retain(|start| also.contains(start));
   }
   if found.is_empty() {
      found = builder_through_helpers(ix, &ids.iter().map(|id| loaders(id)).collect::<Vec<_>>());
   }
   one(&format!("the {what} menu builder"), &found)
}

#[cfg(desktop_locators)]
fn builder_through_helpers(ix: &Index<'_>, loaders: &[Vec<usize>]) -> Vec<usize> {
   let mut candidates = loaders
      .iter()
      .flatten()
      .filter_map(|&start| ix.func(start).ok())
      .flat_map(|func| {
         let callers = func
            .callers()
            .iter()
            .map(|caller| caller.start)
            .collect::<Vec<_>>();
         std::iter::once(func.start).chain(callers)
      })
      .collect::<Vec<_>>();
   candidates.sort_unstable();
   candidates.dedup();
   candidates.retain(|&start| {
      let Ok(func) = ix.func(start) else {
         return false;
      };
      let mut reach = func.calls();
      reach.push(start);
      loaders
         .iter()
         .all(|id| id.iter().any(|loader| reach.contains(loader)))
   });
   let outer = candidates
      .iter()
      .copied()
      .filter(|&start| {
         ix.func(start).is_ok_and(|func| {
            func
               .calls()
               .iter()
               .any(|callee| *callee != start && candidates.contains(callee))
         })
      })
      .collect::<Vec<_>>();
   candidates.retain(|start| !outer.contains(start));
   candidates
}

#[cfg(desktop_locators)]
const MENU_HEAD: usize = 64;

#[cfg(desktop_locators)]
fn target_menu(ix: &Index<'_>, what: &str, ids: &[&[u8]]) -> Found<usize> {
   let build = builder_of(ix, what, ids)?;
   menu_entry(ix, what, build)?;
   Ok(build)
}

#[cfg(desktop_locators)]
fn menu_entry(ix: &Index<'_>, what: &str, build: usize) -> Found<()> {
   let id = ix.isa.slot_arg(0).ok_or("ISA has no first argument register")?;
   crate::locate::hookable(ix, build)?;
   let func = ix.func(build)?;
   if crate::locate::stack_arity(ix, &func).is_some_and(|args| args > 8) {
      return Err(format!("the {what} menu takes more than eight arguments"));
   }
   let steps = func.flat_steps();
   let head = &steps[..steps.len().min(MENU_HEAD)];
   let mut by_value = true;
   flow::follow(ix.isa, head, id, |step, holds| {
      match step.op {
         Op::Load { base, .. } | Op::LoadPair { base, .. } if holds(base) => by_value = false,
         _ => {},
      }
   });
   if by_value {
      Ok(())
   } else {
      Err(format!("the {what} menu takes a pointer, not an id"))
   }
}

#[cfg(desktop_locators)]
fn wrapping_menu(
   ix: &Index<'_>,
   what: &str,
   build: usize,
   item_size: usize,
) -> Found<(usize, usize)> {
   let id = ix.isa.slot_arg(0).ok_or("ISA has no first argument register")?;
   let mut callers = ix
      .func(build)?
      .callers()
      .iter()
      .map(|caller| caller.start)
      .collect::<Vec<usize>>();
   callers.sort_unstable();
   callers.dedup();
   let outer = one(&format!("the {what} menu wrapper"), &callers)?;
   let func = ix.func(outer)?;
   let mut forwards = false;
   flow::follow(ix.isa, &func.flat_steps(), id, |step, holds| {
      if step.op == Op::Call(build) && holds(id) {
         forwards = true;
      }
   });
   if !forwards {
      return Err(format!("the {what} menu wrapper {outer:#x} doesn't pass its id on"));
   }
   menu_entry(ix, what, outer)?;
   let rows = menu_rows(ix, outer, item_size)?;
   Ok((outer, rows))
}

#[cfg(desktop_locators)]
fn menu_rows(ix: &Index<'_>, build: usize, item_size: usize) -> Found<usize> {
   let vec = ix.isa.slot_arg(0).ok_or("ISA has no first argument register")?;
   let walks = |callee: usize| {
      crate::locate::hookable(ix, callee).is_ok()
         && ix.func(callee).is_ok_and(|func| {
            if crate::locate::stack_arity(ix, &func).is_some_and(|args| args > 8) {
               return false;
            }
            let head = func.head(MENU_HEAD);
            let reads_len = head.iter().any(|step| {
               matches!(
                  step.op,
                  Op::Load {
                     base,
                     offset: 0x10,
                     size: 8,
                     ..
                  } if base == vec
               )
            });
            let strides = head.iter().any(|step| {
               match step.op {
                  Op::Offset { offset, .. } => {
                     usize::try_from(offset).is_ok_and(|at| at == item_size)
                  },
                  Op::Imm { value, .. } => {
                     usize::try_from(value).is_ok_and(|size| size == item_size)
                  },
                  _ => false,
               }
            });
            reads_len && strides
         })
   };
   let mut calls = ix.func(build)?.calls();
   calls.sort_unstable();
   calls.dedup();
   let direct = calls
      .iter()
      .copied()
      .filter(|&callee| walks(callee))
      .collect::<Vec<usize>>();
   if !direct.is_empty() {
      return only(direct, "the menu rows step");
   }
   let mut behind = Vec::new();
   for callee in calls {
      let Ok(func) = ix.func(callee) else {
         continue;
      };
      behind.extend(func.calls().into_iter().filter(|&step| walks(step)));
   }
   only(behind, "the menu rows step")
}

#[cfg(desktop_locators)]
pub fn target_menus(ix: &Index<'_>, item_size: usize) -> Found<TargetMenus> {
   if !matches!(ix.isa, crate::index::Isa::X86_64 { .. }) {
      return Err("target context menus are x86-64 only".to_owned());
   }
   let menu = |what: &str, ids: &[&[u8]]| {
      let build = target_menu(ix, what, ids)?;
      match menu_rows(ix, build, item_size) {
         Ok(rows) => {
            Ok(TargetMenu {
               build,
               rows,
               id_arg: 0,
               items: None,
            })
         },
         Err(err) => {
            match wrapping_menu(ix, what, build, item_size) {
               Ok((build, rows)) => {
                  Ok(TargetMenu {
                     build,
                     rows,
                     id_arg: 0,
                     items: None,
                  })
               },
               Err(outer) => {
                  item_menu(ix, build)
                     .map_err(|other| format!("{what} menu: {err}; {outer}; {other}"))
               },
            }
         },
      }
   };
   let menus = TargetMenus {
      user:    menu("user", &[b"GuildUserContextMenu", b"DMUserContextMenu"]),
      channel: menu("channel", &[
         b"COLLAPSE_ALL_CATEGORIES",
         b"EDIT_CHANNEL",
         b"COPY_ID_CHANNEL",
      ]),
      guild:   menu("server", &[
         b"GUILD_SERVER_LOCKDOWN_CONTEXT_MENU_LOCK",
         b"MOVE_TO_MENU",
         b"REPORT_SERVER_NO_NAME",
      ]),
   };
   match (&menus.user, &menus.channel, &menus.guild) {
      (Err(user), Err(channel), Err(guild)) => Err(format!("{user}; {channel}; {guild}")),
      _ => Ok(menus),
   }
}

#[cfg(desktop_locators)]
fn item_menu(ix: &Index<'_>, build: usize) -> Found<TargetMenu> {
   let func = ix.func(build)?;
   let mut counts = HashMap::<usize, usize>::new();
   for callee in func.calls() {
      *counts.entry(callee).or_default() += 1;
   }
   let build_steps = func.flat_steps();
   let inlined = inlined_push(ix, &build_steps, &regs_of(ix, &build_steps), None, 8);
   let push = inlined
      .map(|(push, _)| push)
      .or_else(|| {
         counts
            .iter()
            .filter(|&(_, &count)| count >= 8)
            .max_by_key(|&(_, &count)| count)
            .map(|(&push, _)| push)
      })
      .ok_or("the server menu pushes no rows")?;
   let copied = ix
      .func(push)?
      .head(MENU_HEAD)
      .iter()
      .find_map(|step| {
         match step.op {
            Op::Imm { value, .. } => usize::try_from(value).ok(),
            _ => None,
         }
         .filter(|size| (0x100..=layout::SCRATCH_CAP).contains(size))
      });
   let size = inlined
      .map(|(_, size)| size)
      .or(copied)
      .ok_or("the server menu's push copies no item size")?;
   let rows = menu_rows(ix, build, size)?;
   let new = item_new(ix, &build_steps, b"privacy")?;
   let text = ix
      .func(new)?
      .head(16)
      .iter()
      .find_map(|step| match step.op {
         Op::Call(target) => Some(target),
         _ => None,
      })
      .ok_or("the server menu item constructor makes no id")?;
   let id_arg = id_arg(ix, &func.head(MENU_HEAD))
      .ok_or_else(|| format!("the server menu {build:#x} takes no id"))?;
   let (select, action_tag) = item_select(ix, &func)?;
   Ok(TargetMenu {
      build,
      rows,
      id_arg,
      items: Some(ItemMenu {
         size,
         push,
         new,
         text,
         select,
         action_tag,
      }),
   })
}

#[cfg(desktop_locators)]
pub(super) fn item_new(ix: &Index<'_>, steps: &[Step], id: &[u8]) -> Found<usize> {
   let (Some(ptr), Some(len)) = (ix.isa.slot_arg(0), ix.isa.slot_arg(1)) else {
      return Err("ISA has no argument registers".to_owned());
   };
   let mut addr = None;
   let mut size = None;
   let mut found = Vec::new();
   for step in steps {
      match step.op {
         Op::Addr { reg, target } if reg == ptr => addr = Some(target),
         Op::Imm { reg, value } if reg == len => size = Some(value),
         Op::Call(target) => {
            let named = addr.and_then(|at| ix.image.read(at, id.len())) == Some(id);
            if named && size == u64::try_from(id.len()).ok() {
               found.push(target);
            }
            addr = None;
            size = None;
         },
         _ => {
            if step.writes & (1 << ptr) != 0 {
               addr = None;
            }
            if step.writes & (1 << len) != 0 {
               size = None;
            }
         },
      }
   }
   found.sort_unstable();
   found.dedup();
   only(found, "the server menu item constructor")
}

#[cfg(desktop_locators)]
fn id_arg(ix: &Index<'_>, head: &[Step]) -> Option<usize> {
   let sp = ix.isa.sp();
   let args = (0..3).map(|at| ix.isa.slot_arg(at)).collect::<Option<Vec<Reg>>>()?;
   let mut live = args.clone();
   let mut frames = HashSet::from([sp]);
   let mut sized = false;
   for step in head {
      let probe = std::mem::replace(&mut sized, matches!(step.op, Op::Imm { reg: 0, .. }));
      match step.op {
         Op::Offset { reg, base, .. } if frames.contains(&base) => {
            frames.insert(reg);
         },
         Op::Store {
            value: Value::Reg(value),
            base,
            size: 8,
            ..
         } if frames.contains(&base) => {
            if let Some(arg) = live.iter().position(|&reg| reg == value) {
               return Some(arg);
            }
         },
         Op::Call(_) if !probe => return None,
         _ => {},
      }
      for (arg, reg) in live.iter_mut().zip(&args) {
         if step.writes & (1 << *reg) != 0 {
            *arg = Reg::MAX;
         }
      }
   }
   None
}

#[cfg(desktop_locators)]
pub(super) fn item_select(ix: &Index<'_>, build: &Func<'_>) -> Found<(usize, u64)> {
   let out = ix.isa.slot().ok_or("ISA has no return slot")?;
   let mut found = Vec::new();
   for caller in build.callers().iter() {
      for step in caller.flat_steps() {
         let Op::Addr { target, .. } = step.op else {
            continue;
         };
         let words = (0..6)
            .map(|slot| ix.image.read_usize(target + slot * 8))
            .collect::<Option<Vec<usize>>>();
         let Some([_, size, align, _, _, call]) = words.as_deref() else {
            continue;
         };
         if *size > 0x100 || !align.is_power_of_two() || ix.func(*call).is_err() {
            continue;
         }
         let Ok(handler) = ix.func(*call) else {
            continue;
         };
         let mut tag = None;
         let mut vtable = false;
         flow::follow(ix.isa, &handler.head(MENU_HEAD), out, |step, holds| {
            if let Some((base, 0, 8)) = clears(ix, step)
               && holds(base)
            {
               tag = Some(0);
            }
            match step.op {
               Op::Store {
                  value: Value::Imm(value),
                  base,
                  offset: 0,
                  size: 8,
               } if holds(base) => tag = Some(value),
               Op::Store {
                  base,
                  offset: 16,
                  size: 8,
                  ..
               } if holds(base) => vtable = true,
               _ => {},
            }
         });
         if let Some(tag) = tag.filter(|_| vtable) {
            found.push((*call, tag));
         }
      }
   }
   found.sort_unstable();
   found.dedup();
   only(found, "the server menu's click handler")
}

#[cfg(desktop_locators)]
pub fn icon_names(image: &Image<'_>) -> Found<Vec<String>> {
   const NAME: usize = 128;
   let mut names = image
      .find_bytes_iter(b"icons/")
      .filter_map(|at| {
         let rest = image.read(at + 6, NAME)?;
         let end = rest.iter().position(|byte| !byte.is_ascii_alphanumeric())?;
         (end > 0 && rest[end..].starts_with(b".svg"))
            .then(|| String::from_utf8_lossy(&rest[..end]).into_owned())
      })
      .collect::<Vec<_>>();
   names.sort_unstable();
   names.dedup();
   let has = |name: &str| {
      names
         .binary_search_by(|probe| probe.as_str().cmp(name))
         .is_ok()
   };
   if names.len() < 100 || !["Copy", "Id", "Link", "Trash"].into_iter().all(has) {
      return Err(format!("icon table holds {} names", names.len()));
   }
   Ok(names)
}
