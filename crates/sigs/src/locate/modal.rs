use std::collections::{
   BTreeSet,
   HashMap,
   HashSet,
   VecDeque,
};

use iced_x86::{
   Decoder,
   FlowControl,
   Mnemonic,
};
use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Native,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Val,
         walk,
      },
   },
   layout,
   locate::{
      clear_winner,
      entry_hookable,
      gpui_layout::DivLayout,
      scroll::VecPush,
      stack_arity,
   },
   one,
};

const BUTTON_TYPE: &[u8] = b"mana_gpui::components::button::Button";

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Modal {
   pub overlay_render:      usize,
   pub overlay_args:        usize,
   pub overlay_scope:       Option<Scope>,
   pub vec_push_any:        VecPush,
   pub modal_new:           usize,
   pub modal_into_any:      usize,
   pub modal_child_div:     usize,
   pub modal_footer_button: usize,
   pub div_id:              usize,
   pub dismiss:             Dismiss,
   pub layout:              ModalLayout,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ModalLayout {
   pub size:     usize,
   pub children: usize,
   pub footer:   usize,
   pub subtitle: usize,
   pub on_close: usize,
   pub scale:    usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Scope {
   pub arg:   usize,
   pub value: u8,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Dismiss {
   pub mouse_down_listeners: usize,
   pub listener_push:        VecPush,
   pub hitbox_is_hovered:    usize,
   pub propagate_event:      usize,
   pub button:               usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct HitboxBehavior {
   pub offset:        usize,
   pub should_insert: usize,
   pub insert_hitbox: usize,
}

pub fn hitbox_behavior(
   ix: &Index<'_>,
   div: &DivLayout,
   mouse_down_listeners: usize,
) -> Found<HitboxBehavior> {
   const HEAD: usize = 3;
   const MAX_SIZE: usize = 0x300;
   const MIN_CHECKS: usize = 8;
   const AFTER_CHECK: usize = 16;
   const BEFORE_INSERT: usize = 6;
   let first = ix.isa.arg(0).ok_or("no argument registers")?;
   let behavior_check = |step: &Step| -> Option<usize> {
      let offset = match step.op {
         Op::CmpMem {
            base,
            offset,
            size: 1,
            value: 0,
         }
         | Op::Load {
            base,
            offset,
            size: 1,
            ..
         } if base == first => offset,
         _ => return None,
      };
      usize::try_from(offset)
         .ok()
         .filter(|&offset| offset > mouse_down_listeners && offset < div.interactivity_size)
   };
   let listener_len = mouse_down_listeners..mouse_down_listeners + 0x18;
   let checks_listeners = |steps: &[Step]| {
      let mut wide = HashSet::new();
      let mut down = false;
      for step in steps {
         if let Op::CmpMem {
            base,
            offset,
            size: 8 | 4,
            value: 0,
         }
         | Op::Load {
            base,
            offset,
            size: 8 | 4,
            ..
         } = step.op
            && base == first
            && let Ok(offset) = usize::try_from(offset)
            && offset < div.interactivity_size
         {
            down |= listener_len.contains(&offset);
            wide.insert(offset);
         }
      }
      down && wide.len() >= MIN_CHECKS
   };
   let candidates = ix
      .heads(HEAD, |head| {
         head
            .iter()
            .take(2)
            .any(|step| behavior_check(step).is_some())
      })
      .filter(|func| func.size() <= MAX_SIZE && checks_listeners(&func.steps()));
   let mut found = Vec::new();
   for func in candidates.iter() {
      let Some(offset) = func.head(HEAD).iter().take(2).find_map(behavior_check) else {
         continue;
      };
      let mut inserts = BTreeSet::new();
      for caller in func.callers().iter() {
         let steps = caller.steps();
         for (at, step) in steps.iter().enumerate() {
            if step.op != Op::Call(func.start) {
               continue;
            }
            let window = &steps[at + 1..steps.len().min(at + 1 + AFTER_CHECK)];
            let Some(load) = window.iter().position(|step| {
               matches!(step.op, Op::Load { reg, offset: read, size: 1, .. }
                  if usize::try_from(read) == Ok(offset)
                     && (0..8).any(|n| ix.isa.arg(n) == Some(reg)))
            }) else {
               continue;
            };
            let insert = window[load + 1..]
               .iter()
               .take(BEFORE_INSERT)
               .find_map(|step| {
                  match step.op {
                     Op::Call(target) if target != func.start => Some(target),
                     _ => None,
                  }
               });
            inserts.extend(insert);
         }
      }
      if let [insert_hitbox] = inserts.into_iter().collect::<Vec<_>>()[..] {
         found.push(HitboxBehavior {
            offset,
            should_insert: func.start,
            insert_hitbox,
         });
      }
   }
   let offsets = found
      .iter()
      .map(|found| found.offset)
      .collect::<BTreeSet<_>>();
   if offsets.len() != 1 {
      return Err(format!("hitbox behavior: {found:x?}"));
   }
   found
      .first()
      .copied()
      .ok_or_else(|| "hitbox behavior not found".to_owned())
}

pub fn modal(ix: &Index<'_>, div_into_any: usize, div: &DivLayout) -> Found<Modal> {
   let modal_new = modal_new(ix)?;
   let (modal_into_any, size) = into_any(ix, super::hosted_type(ix, "modal::Modal"), "Modal")?;
   let (button_into_any, _) = into_any(ix, ix.text(BUTTON_TYPE), "Button")?;
   let most_called = |what: &str, found: &[(usize, VecPush, usize)]| {
      let counts = found
         .iter()
         .enumerate()
         .map(|(at, &(func, ..))| (ix.call_sites(func).len(), at));
      clear_winner(what, counts, 4).map(|at| found[at])
   };
   let footers = pushers(ix, button_into_any, size);
   let (modal_footer_button, vec_push_any, footer) = most_called("Modal::footer_button", &footers)?;
   let children = pushers(ix, div_into_any, size)
      .into_iter()
      .filter(|&(func, push, vec)| {
         func != modal_footer_button && push == vec_push_any && vec != footer
      })
      .collect::<Vec<_>>();
   let (modal_child_div, _, children) = most_called("Modal::child<Div>", &children)?;
   let setters = ix
      .func(modal_new)?
      .callers()
      .into_iter()
      .flat_map(|caller| caller.calls())
      .filter(|&setter| setter != modal_new)
      .collect::<BTreeSet<_>>()
      .into_iter()
      .filter_map(|setter| ix.func(setter).ok())
      .filter(|func| func.size() <= 0x180 && copies(ix.isa, &func.flat_steps(), size))
      .collect::<Vec<_>>();
   let (overlay, overlay_args, overlay_scope) = overlay_render(ix)?;
   if !OVERLAY_ARGS.contains(&overlay_args) {
      return Err(format!(
         "Workspace::render_overlays takes {overlay_args} arguments"
      ));
   }
   Ok(Modal {
      overlay_render: overlay.start,
      overlay_args,
      overlay_scope,
      vec_push_any,
      modal_new,
      modal_into_any,
      modal_child_div,
      modal_footer_button,
      div_id: div_id(ix)?,
      dismiss: dismiss(ix, div)?,
      layout: ModalLayout {
         size,
         children,
         footer,
         subtitle: subtitle(ix, &setters, size)?,
         on_close: on_close(ix, &setters, size)?,
         scale: scale(ix, modal_new, size)?,
      },
   })
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Deferred {
   pub into_any: usize,
   pub priority: usize,
}

pub fn deferred(ix: &Index<'_>) -> Found<Deferred> {
   const TOP_BAND: u64 = 0x5000_0000;
   const REACH: usize = 60;
   let child = ix.isa.slot_arg(0).ok_or("no argument registers")?;
   let mut found = BTreeSet::new();
   for func in ix.literal(b"overlay-dialog").iter() {
      let steps = func.steps();
      for (at, step) in steps.iter().enumerate() {
         let Op::Imm {
            reg: band,
            value: TOP_BAND,
         } = step.op
         else {
            continue;
         };
         let (mut priority, mut element) = (None, None);
         for step in steps[at + 1..].iter().take(REACH) {
            match step.op {
               Op::Store {
                  value: Value::Reg(value),
                  base,
                  offset,
                  size: 8,
               } if value == band => priority = Some((base, offset)),
               Op::Offset { reg, base, offset } if reg == child => element = Some((base, offset)),
               Op::Move { dst, src } if dst == child => element = Some((src, 0)),
               Op::Call(target) => {
                  if let (Some((base, at)), Some((from, start))) = (priority, element)
                     && base == from
                     && let Ok(priority) = usize::try_from(at - start)
                  {
                     found.insert((target, priority));
                  }
                  break;
               },
               _ => {},
            }
         }
      }
   }
   let found = found.into_iter().collect::<Vec<_>>();
   let (into_any, priority) = one("deferred element", &found)?;
   if priority != layout::ANY_ELEMENT {
      return Err(format!("deferred element keeps its priority at {priority:#x}"));
   }
   Ok(Deferred { into_any, priority })
}

pub fn dismiss(ix: &Index<'_>, div: &DivLayout) -> Found<Dismiss> {
   let backdrop =
      |outlined| overlay_draw(ix).and_then(|draw| backdrop_dismiss(ix, &draw, div, outlined));
   backdrop(false)
      .or_else(|err| interactivity_dismiss(ix, div)?.ok_or(err))
      .or_else(|err| backdrop(true).map_err(|_| err))
}

fn interactivity_dismiss(ix: &Index<'_>, div: &DivLayout) -> Found<Option<Dismiss>> {
   const ARENA_PANIC: &[u8] = b"attempted to dereference an ArenaRef after its Arena was cleared";
   const AFTER: usize = 5;
   let first = ix.isa.arg(0).ok_or("no argument registers")?;
   let reads = |steps: &[Step]| {
      matches!(steps[0].op, Op::Load { reg, base, offset, size: 8 }
         if reg == ix.isa.ret()
            && base == first
            && usize::try_from(offset) == Ok(div.interactivity))
         && steps[1..]
            .iter()
            .find(|step| {
               !matches!(step.op, Op::LoadPair {
                  regs: [29, 30],
                  base: 31,
                  ..
               })
            })
            .is_some_and(|step| step.op == Op::Ret)
   };
   let accessors = ix
      .text(ARENA_PANIC)
      .into_iter()
      .flat_map(|hit| ix.loaders(hit..hit + 1))
      .filter(|func| {
         let steps = func.steps();
         steps.len() <= 24 && (0..steps.len()).any(|at| reads(&steps[at..]))
      })
      .map(|func| func.start)
      .collect::<BTreeSet<_>>();
   let mut by_vec = Vec::<(usize, Dismiss)>::new();
   for site in accessors
      .into_iter()
      .flat_map(|accessor| ix.call_sites(accessor))
   {
      let Some(parent) = ix.function(site) else {
         continue;
      };
      let steps = parent.steps();
      let Some(found) = steps
         .iter()
         .skip_while(|step| step.at != site)
         .skip(1)
         .take(AFTER)
         .find_map(|step| {
            match step.op {
               Op::Call(callee) => Some(callee),
               _ => None,
            }
         })
         .and_then(|callee| ix.func(callee).ok())
         .filter(|func| func.steps().len() <= 24)
         .and_then(|func| on_mouse_down(ix, &func, div.interactivity_size, false))
      else {
         continue;
      };
      match by_vec
         .iter_mut()
         .find(|(_, seen)| seen.mouse_down_listeners == found.mouse_down_listeners)
      {
         Some((count, _)) => *count += 1,
         None => by_vec.push((1, found)),
      }
   }
   by_vec.sort_by_key(|&(count, _)| std::cmp::Reverse(count));
   let Some(&(top, best)) = by_vec.first() else {
      return Ok(None);
   };
   if by_vec.iter().any(|(_, found)| {
      found.hitbox_is_hovered != best.hitbox_is_hovered
         || found.propagate_event != best.propagate_event
   }) {
      return Err(format!("on_mouse_down helpers disagree: {by_vec:x?}"));
   }
   let lowest = by_vec
      .iter()
      .all(|(_, found)| found.mouse_down_listeners >= best.mouse_down_listeners);
   if by_vec
      .get(1)
      .is_some_and(|&(next, _)| top < 3 * next && !(lowest && top > next))
   {
      return Err(format!("on_mouse_down is ambiguous: {by_vec:x?}"));
   }
   Ok(Some(best))
}

const OVERLAY_ARGS: std::ops::RangeInclusive<usize> = 4..=12;

fn overlay_render<'ix>(ix: &'ix Index<'ix>) -> Found<(Func<'ix>, usize, Option<Scope>)> {
   const THUNK: usize = 0x40;
   let draw = overlay_draw(ix)?;
   let arity = |func: &Func<'_>| stack_arity(ix, func).unwrap_or(5);
   let dialogs = ix.text(b"overlay-dialog");
   let lists = draw
      .callers()
      .filter(|caller| caller.loads().iter().any(|target| dialogs.contains(target)));
   if lists.is_empty() {
      return Ok((draw, arity(&draw), None));
   }
   let list = lists.one("overlay list render")?;
   let thunk = list
      .callers()
      .filter(|caller| caller.size() <= THUNK)
      .one("main window overlay render")?;
   let args = stack_arity(ix, &list)
      .map_or_else(|| shifted_args(ix, &thunk), |arity| arity.checked_sub(1))
      .ok_or("overlay list render's arguments did not decode")?;
   if let Some(scope) = thunk_scope(ix, &thunk)
      && entry_hookable(ix, list.start).is_ok()
   {
      return Ok((list, args + 1, Some(scope)));
   }
   if ix.call_sites(list.start).len() > 2 {
      return Err("the main window overlay thunk is inlined and sets no scope".to_owned());
   }
   entry_hookable(ix, thunk.start)?;
   Ok((thunk, args, None))
}

fn thunk_scope(ix: &Index<'_>, thunk: &Func<'_>) -> Option<Scope> {
   let sret = usize::from(ix.isa == Isa::Aarch64);
   let steps = thunk.steps();
   let mut scopes = steps
      .iter()
      .take_while(|step| !matches!(step.op, Op::Call(_) | Op::Jump(_)))
      .filter_map(|step| {
         let Op::Imm { reg, value } = step.op else {
            return None;
         };
         let arg = (0..8).find(|&n| ix.isa.arg(n) == Some(reg))?;
         Some(Scope {
            arg:   arg + sret,
            value: u8::try_from(value).or_else(|_| i8::try_from(value).map(i8::cast_unsigned)).ok()?,
         })
      });
   let scope = scopes.next()?;
   scopes.next().is_none().then_some(scope)
}

fn shifted_args(ix: &Index<'_>, thunk: &Func<'_>) -> Option<usize> {
   let index = |reg| (0..8).find(|&n| ix.isa.arg(n) == Some(reg));
   let mut shifted = thunk
      .steps()
      .iter()
      .take_while(|step| !matches!(step.op, Op::Call(_) | Op::Jump(_)))
      .filter_map(|step| {
         match step.op {
            Op::Move { dst, src } => {
               let (to, from) = (index(dst)?, index(src)?);
               (to == from + 1).then_some(to)
            },
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   shifted.sort_unstable();
   let (&low, &high) = (shifted.first()?, shifted.last()?);
   let sret = usize::from(ix.isa != Isa::Aarch64);
   (shifted.len() == high - low + 1).then_some(high + 1 - sret)
}

fn overlay_draw<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   let text = one(
      "nav-overlay-popout-layer",
      &ix.text(b"nav-overlay-popout-layer"),
   )?;
   ix.loaders(text..text + 1).one("overlay draw")
}

fn modal_new(ix: &Index<'_>) -> Found<usize> {
   const ID: &[u8] = b"mana-modal";
   let mut ranked = BTreeSet::new();
   for hit in ix.text(ID) {
      if ix.image.read(hit + ID.len(), 1) == Some(b"-") {
         continue;
      }
      let loaders = ix.loaders(hit..hit + 1);
      if loaders.iter().any(|func| func.size() > 0x4000) {
         ranked.extend(
            loaders
               .iter()
               .filter(|func| func.size() <= 0x800)
               .map(|func| (ix.call_sites(func.start).len(), func.start)),
         );
      }
   }
   let modal_new = clear_winner("Modal::new", ranked, 4)?;
   if !takes_shared_title(ix, modal_new)? {
      return Err(format!(
         "Modal::new {modal_new:#x} takes no SharedString title"
      ));
   }
   Ok(modal_new)
}

fn takes_shared_title(ix: &Index<'_>, modal_new: usize) -> Found<bool> {
   let Some(title) = ix.isa.slot_arg(0) else {
      return Ok(false);
   };
   let steps = ix.func(modal_new)?.flat_steps();
   let titles = super::selectable::holders(ix.isa, &steps, title);
   Ok(steps
      .iter()
      .zip(&titles)
      .take_while(|(step, _)| !matches!(step.op, Op::Call(_)))
      .any(|(step, mask)| {
         matches!(step.op, Op::Load { base, offset: 16, size: 8, .. } if mask & 1 << base != 0)
      }))
}

fn copies(isa: Isa, steps: &[Step], size: usize) -> bool {
   let movsb = matches!(isa, Isa::X86_64 { .. }).then_some(1);
   steps.iter().any(|step| {
      matches!(step.op, Op::Imm { reg, value }
         if (Some(reg) == isa.arg(2) || Some(reg) == movsb) && usize::try_from(value) == Ok(size))
   })
}

fn into_any(ix: &Index<'_>, names: Vec<usize>, label: &str) -> Found<(usize, usize)> {
   let length = ix.isa.arg(2).ok_or("no argument registers")?;
   let mut found = Vec::new();
   for func in names.into_iter().flat_map(|hit| ix.loaders(hit..hit + 1)) {
      if func.size() >= 0x100 || found.iter().any(|&(start, _)| start == func.start) {
         continue;
      }
      let sizes = func
         .flat_steps()
         .iter()
         .filter_map(|step| {
            match step.op {
               Op::Imm { reg, value } if reg == length => usize::try_from(value).ok(),
               _ => None,
            }
         })
         .filter(|size| (0x40..0x2000).contains(size))
         .collect::<Vec<_>>();
      if let [size] = sizes[..] {
         found.push((func.start, size));
      }
   }
   let (func, size) = one(label, &found)?;
   if size > layout::SCRATCH_CAP {
      return Err(format!(
         "{label} is {size:#x} bytes, the runtime reserves {:#x}",
         layout::SCRATCH_CAP
      ));
   }
   Ok((func, size))
}

fn pushers(ix: &Index<'_>, element_into_any: usize, size: usize) -> Vec<(usize, VecPush, usize)> {
   let (Some(vec_arg), Some(element_arg)) = (ix.isa.arg(0), ix.isa.arg(1)) else {
      return Vec::new();
   };
   let mut entries = vec![element_into_any];
   if let Ok(func) = ix.func(element_into_any)
      && let [step] = func.steps()[..]
      && let Op::Jump(target) = step.op
   {
      entries.push(target);
   }
   let callers = entries
      .iter()
      .filter_map(|&entry| ix.func(entry).ok())
      .flat_map(|entry| entry.flat_callers())
      .filter(|func| func.size() <= 0x180)
      .collect::<Vec<_>>();
   let shared = callers
      .iter()
      .filter_map(|func| {
         let steps = func.flat_steps();
         if !copies(ix.isa, &steps, size) {
            return None;
         }
         let mut push = None;
         walk(ix.isa, &steps, |index, step, regs| {
            let (Op::Call(target) | Op::Jump(target)) = step.op else {
               return;
            };
            if push.is_some() || !matches!(regs[usize::from(element_arg)], Val::Stack(_)) {
               return;
            }
            let vec = steps[..index]
               .iter()
               .rev()
               .take(6)
               .find(|before| before.writes & 1 << vec_arg != 0)
               .and_then(|before| {
                  match before.op {
                     Op::Offset { reg, base, offset }
                        if reg == vec_arg
                           && base != ix.isa.sp()
                           && !matches!(regs[usize::from(base)], Val::Stack(_)) =>
                     {
                        usize::try_from(offset)
                           .ok()
                           .filter(|vec| (1..0x100).contains(vec))
                     },
                     _ => None,
                  }
               });
            push = vec.map(|vec| (func.start, VecPush::Call(target), vec));
         });
         push
      })
      .collect::<BTreeSet<_>>();
   if !shared.is_empty() {
      return shared.into_iter().collect();
   }
   callers
      .iter()
      .filter_map(|func| inlined_pusher(ix, func, &entries, size))
      .collect::<BTreeSet<_>>()
      .into_iter()
      .collect()
}

fn inlined_pusher(
   ix: &Index<'_>,
   func: &Func<'_>,
   entries: &[usize],
   size: usize,
) -> Option<(usize, VecPush, usize)> {
   const ELEMENT: u64 = 32;
   let (vec_arg, element_arg) = (ix.isa.arg(0)?, ix.isa.slot_arg(0)?);
   let steps = func.flat_steps();
   if !copies(ix.isa, &steps, size) {
      return None;
   }
   let elements = super::selectable::holders(ix.isa, &steps, ix.isa.slot_arg(1)?);
   let calls = steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         match step.op {
            Op::Call(target) => Some((at, target)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let &[(converted, into_any), (grown, grow), ..] = &calls[..] else {
      return None;
   };
   if !entries.contains(&into_any) || elements[converted] & 1 << element_arg == 0 {
      return None;
   }
   let Op::Offset { reg, base, offset } = steps[grown - 1].op else {
      return None;
   };
   let len = steps[converted..grown].iter().any(|step| {
      matches!(step.op, Op::Load { base, offset: at, size: 8, .. }
         if at == offset + 16 && base != ix.isa.sp())
   });
   let vec = usize::try_from(offset)
      .ok()
      .filter(|vec| (1..0x100).contains(vec))?;
   (reg == vec_arg
      && base != ix.isa.sp()
      && len
      && super::scroll::grows_elements(ix, grow, vec_arg, ELEMENT))
   .then_some((func.start, VecPush::Grow(grow), vec))
}

pub fn div_id(ix: &Index<'_>) -> Found<usize> {
   const ID: &[u8] = b"game-server-shop-carousel";
   let (Some(id_arg), Some(len_arg)) = (ix.isa.slot_arg(1), ix.isa.slot_arg(2)) else {
      return Err("no argument registers".to_owned());
   };
   let mut calls = BTreeSet::new();
   for hit in ix.text(ID) {
      for func in ix.loaders(hit..hit + 1) {
         walk(ix.isa, &func.flat_steps(), |_, step, regs| {
            if let Op::Call(callee) = step.op
               && regs[usize::from(id_arg)] == Val::Addr(hit)
               && regs[usize::from(len_arg)] == Val::Imm(ID.len() as u64)
            {
               calls.insert(callee);
            }
         });
      }
   }
   let div_id = one(
      "Div::id call with the carousel id",
      &calls.into_iter().collect::<Vec<_>>(),
   )?;
   let checks_none = ix.func(div_id)?.steps().iter().any(|step| {
      matches!(
         step.op,
         Op::Cmp { value: 0xFF, .. }
            | Op::CmpMem {
               value: 0xFF,
               size: 1,
               ..
            }
      )
   });
   if !checks_none {
      return Err("Div::id element_id check failed".to_owned());
   }
   Ok(div_id)
}

fn subtitle(ix: &Index<'_>, setters: &[Func<'_>], size: usize) -> Found<usize> {
   let self_arg = ix.isa.arg(0).ok_or("no argument registers")?;
   let checks_tag = |steps: &[Step], at: usize| -> Option<(Reg, isize)> {
      let Op::Load {
         reg,
         base,
         offset,
         size: 1,
      } = steps.get(at)?.op
      else {
         return None;
      };
      matches!(steps.get(at + 1)?.op, Op::Cmp { reg: tested, value: 0xFF } if tested == reg)
         .then_some((base, offset))
   };
   let ranked = setters.iter().filter_map(|setter| {
      let steps = setter.flat_steps();
      let field = (0..steps.len()).find_map(|at| {
         if let Some((base, offset)) = checks_tag(&steps, at) {
            let moved = match at.checked_sub(1).map(|before| steps[before].op) {
               Some(Op::Offset {
                  reg,
                  base: from,
                  offset,
               }) if reg == base && from == base => offset,
               _ => 0,
            };
            return Some(offset + moved);
         }
         match (steps[at].op, steps.get(at + 1).map(|step| step.op)) {
            (Op::Offset { reg, base, offset }, Some(Op::Call(helper)))
               if reg == self_arg && base == self_arg =>
            {
               let head = ix.func(helper).ok()?.head(2);
               checks_tag(&head, 0)
                  .filter(|&(base, at)| base == self_arg && at == 0)
                  .map(|_| offset)
            },
            _ => None,
         }
      })?;
      let field = usize::try_from(field)
         .ok()
         .filter(|field| field + 24 <= size)?;
      Some((ix.call_sites(setter.start).len(), field))
   });
   clear_winner("Modal subtitle setter", ranked, 2)
}

fn on_close(ix: &Index<'_>, setters: &[Func<'_>], size: usize) -> Found<usize> {
   let mut votes = HashMap::<usize, usize>::new();
   for setter in setters.iter().filter(|setter| setter.size() <= 0x140) {
      let mut stores = Vec::<(Reg, isize, Val)>::new();
      walk(ix.isa, &setter.flat_steps(), |_, step, regs| {
         match step.op {
            Op::Store {
               value: Value::Reg(value),
               base,
               offset,
               size: 8,
            } => stores.push((base, offset, regs[usize::from(value)])),
            Op::StorePair {
               values: [first, second],
               base,
               offset,
               size: 8,
            } => {
               stores.push((base, offset, regs[usize::from(first)]));
               stores.push((base, offset + 8, regs[usize::from(second)]));
            },
            _ => {},
         }
      });
      let fields = stores
         .iter()
         .filter(|&&(base, offset, _)| {
            base != ix.isa.sp()
               && stores.iter().any(|&(other, next, vtable)| {
                  other == base && next == offset + 8 && matches!(vtable, Val::Addr(_))
               })
         })
         .filter_map(|&(_, offset, _)| usize::try_from(offset).ok())
         .filter(|field| field + 16 <= size)
         .collect::<BTreeSet<_>>();
      for field in fields {
         *votes.entry(field).or_default() += 1;
      }
   }
   clear_winner(
      "Modal on_close store",
      votes.into_iter().map(|(field, count)| (count, field)),
      4,
   )
}

fn scale(ix: &Index<'_>, modal_new: usize, size: usize) -> Found<usize> {
   const AFTER: usize = 12;
   let mut counts = HashMap::<usize, usize>::new();
   for caller in ix.func(modal_new)?.callers() {
      let steps = caller.steps();
      let mut regs = Vec::with_capacity(steps.len());
      walk(ix.isa, &steps, |_, _, before| regs.push(*before));
      for (at, step) in steps.iter().enumerate() {
         if step.op != Op::Call(modal_new) {
            continue;
         }
         let Val::Stack(out) = regs[at][usize::from(ix.isa.sret())] else {
            continue;
         };
         let mut seen = HashSet::new();
         for (index, after) in steps.iter().enumerate().skip(at + 1).take(AFTER) {
            match after.op {
               Op::Call(_) | Op::Jump(_) => break,
               Op::Store {
                  base,
                  offset,
                  size: 1,
                  ..
               } => {
                  if let Val::Stack(stored) = regs[index][usize::from(base)]
                     && let Ok(field) = usize::try_from(stored + offset - out)
                     && field < size
                     && seen.insert(field)
                  {
                     *counts.entry(field).or_default() += 1;
                  }
               },
               _ => {},
            }
         }
      }
   }
   clear_winner(
      "Modal size store",
      counts.into_iter().map(|(field, count)| (count, field)),
      4,
   )
}

fn backdrop_dismiss(
   ix: &Index<'_>,
   overlay: &Func<'_>,
   div: &DivLayout,
   outlined: bool,
) -> Found<Dismiss> {
   const REACH: usize = 0x400;
   const LEVELS: usize = 3;
   let steps = overlay.steps();
   let backdrops = steps
      .iter()
      .filter(|step| {
         matches!(step.op, Op::Addr { target, .. }
            if ix.image.read(target, 8) == Some(b"backdrop"))
      })
      .map(|step| step.at)
      .collect::<Vec<_>>();
   let backdrop = one("backdrop load in render_overlays", &backdrops)?;
   let mut frontier = steps
      .iter()
      .filter(|step| (backdrop..backdrop + REACH).contains(&step.at))
      .filter_map(|step| {
         match step.op {
            Op::Call(callee) => Some(callee),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let mut seen = HashSet::new();
   for _ in 0..LEVELS {
      let mut next = Vec::new();
      for callee in frontier {
         let Ok(func) = ix.func(callee) else {
            continue;
         };
         if func.size() > REACH || !seen.insert(callee) {
            continue;
         }
         if let Some(found) = on_mouse_down(ix, &func, div.interactivity_size, outlined) {
            return Ok(found);
         }
         next.extend(func.calls());
      }
      frontier = next;
   }
   Err("backdrop on_mouse_down not found".to_owned())
}

fn on_mouse_down(
   ix: &Index<'_>,
   func: &Func<'_>,
   interactivity_size: usize,
   outlined: bool,
) -> Option<Dismiss> {
   let isa = ix.isa;
   let [first, event, phase, hitbox] = [0, 1, 2, 3].map(|index| isa.arg(index));
   let (first, event, phase, hitbox) = (first?, event?, phase?, hitbox?);
   let steps = func.flat_steps();
   let (vtable, listeners, listener_push) =
      shared_push(ix, func, &steps, [first, phase], interactivity_size)
         .or_else(|| inlined_push(ix, &steps, first, interactivity_size))?;

   let wrapper = ix.func(ix.image.read_usize(vtable + 0x28)?).ok()?;
   let wrapper = if outlined {
      wrapper.flat_steps()
   } else {
      wrapper.steps()
   };
   let tests_phase = |step: &Step| {
      match step.native {
         Native::X86(Mnemonic::Test) => {
            ix.image
               .read(step.at, usize::from(step.len))
               .is_some_and(|code| {
                  let insn = Decoder::with_ip(64, code, step.at as u64, 0).decode();
                  let tested = insn.op0_register().full_register();
                  insn.op1_register().full_register() == tested
                     && tested.is_gpr64()
                     && usize::from(phase) == tested.number()
               })
         },
         Native::Arm64(Insn::Cbz { rt, .. } | Insn::Tbz { rt, bit: 0, .. }) => rt == phase,
         _ => false,
      }
   };
   if !wrapper.iter().take(6).any(tests_phase) {
      return None;
   }
   let hovered = wrapper
      .iter()
      .position(|step| matches!(step.op, Op::Move { dst, src } if dst == first && src == hitbox))?;
   let (at, hitbox_is_hovered) =
      wrapper
         .iter()
         .enumerate()
         .skip(hovered)
         .take(3)
         .find_map(|(at, step)| {
            match step.op {
               Op::Call(target) => Some((at, target)),
               _ => None,
            }
         })?;
   let button = wrapper[..at].iter().find_map(|step| {
      match step.op {
         Op::Load {
            base,
            offset,
            size: 1,
            ..
         } if base == event => usize::try_from(offset).ok(),
         _ => None,
      }
   })?;
   if !ix.image.is_code(hitbox_is_hovered) {
      return None;
   }
   let after = &wrapper[at + 1..wrapper.len().min(at + 7)];
   let branch = after
      .iter()
      .position(|step| matches!(step.op, Op::Branch(_)))?;
   let cleared = |index: usize, value: Value| {
      match value {
         Value::Imm(imm) => imm == 0,
         Value::Reg(reg) => {
            isa.zero() == Some(reg)
               || after[branch + 1..index]
                  .iter()
                  .rev()
                  .find(|step| step.writes & 1 << reg != 0)
                  .is_some_and(|step| matches!(step.op, Op::Imm { value: 0, .. }))
         },
      }
   };
   let propagate_event = after
      .iter()
      .enumerate()
      .skip(branch + 1)
      .find_map(|(index, step)| {
         match step.op {
            Op::Store {
               value,
               offset,
               size: 1,
               ..
            } if cleared(index, value) => {
               usize::try_from(offset)
                  .ok()
                  .filter(|&offset| offset < 0x10000)
            },
            _ => None,
         }
      })?;
   Some(Dismiss {
      mouse_down_listeners: listeners,
      listener_push,
      hitbox_is_hovered,
      propagate_event,
      button,
   })
}

fn shared_push(
   ix: &Index<'_>,
   func: &Func<'_>,
   steps: &[Step],
   [first, phase]: [Reg; 2],
   interactivity_size: usize,
) -> Option<(usize, usize, VecPush)> {
   let lea = steps
      .iter()
      .rposition(|step| matches!(step.op, Op::Addr { reg, .. } if reg == phase))?;
   let Op::Addr { target: vtable, .. } = steps[lea].op else {
      return None;
   };
   let mut listeners = None;
   flow::follow(ix.isa, steps, first, |step, holds| {
      if let Op::Offset { base, offset, .. } = step.op
         && holds(base)
         && listeners.is_none()
      {
         listeners = usize::try_from(offset)
            .ok()
            .filter(|&vec| vec > 0 && vec + 0x18 <= interactivity_size);
      }
   });
   let push = steps[lea + 1..].iter().find_map(|step| {
      match step.op {
         Op::Call(target) => Some(target),
         Op::Jump(target) if !(func.start..func.end).contains(&target) => Some(target),
         _ => None,
      }
   })?;
   ix.image
      .is_code(push)
      .then_some((vtable, listeners?, VecPush::Call(push)))
}

fn inlined_push(
   ix: &Index<'_>,
   steps: &[Step],
   first: Reg,
   interactivity_size: usize,
) -> Option<(usize, usize, VecPush)> {
   let holds = super::selectable::holders(ix.isa, steps, first);
   let (at, vec, grow) = steps.windows(2).enumerate().find_map(|(at, pair)| {
      let (Op::Offset { reg, base, offset }, Op::Call(grow)) = (pair[0].op, pair[1].op) else {
         return None;
      };
      let vec = usize::try_from(offset)
         .ok()
         .filter(|&vec| vec > 0 && vec + 0x18 <= interactivity_size)?;
      let counted = steps[..at].iter().zip(&holds).any(|(step, mask)| {
         matches!(step.op, Op::Load { base, offset: len, size: 8, .. }
            if mask & 1 << base != 0 && len == offset + 16)
      });
      (reg == first && holds[at] & 1 << base != 0 && counted).then_some((at, vec, grow))
   })?;
   let vtable = steps[..at].iter().rev().find_map(|step| {
      match step.op {
         Op::Addr { target, .. } => Some(target),
         _ => None,
      }
   })?;
   Some((vtable, vec, super::scroll::pair_push(ix, grow)?))
}

pub fn animation_frame(ix: &Index<'_>) -> Found<usize> {
   const NEAR: usize = 28;
   const INLINED: usize = 64;
   animation_frame_within(ix, NEAR)
      .or_else(|err| animation_frame_within(ix, INLINED).map_err(|_| err))
}

fn animation_frame_within(ix: &Index<'_>, root_steps: usize) -> Found<usize> {
   const DEPTH: usize = 4;
   const VISITS: usize = 96;
   let scrim = one("modal-layer-scrim", &ix.text(b"modal-layer-scrim"))?;
   let roots = ix
      .loads_of(scrim..scrim + 1)
      .into_iter()
      .filter_map(|(site, _)| Some((ix.function(site)?.steps(), site)))
      .flat_map(|(steps, site)| {
         let after = steps
            .into_iter()
            .skip_while(move |step| step.at != site)
            .skip(1);
         after.take(root_steps).filter_map(|step| {
            match step.op {
               Op::Call(callee) => Some(callee),
               _ => None,
            }
         })
      })
      .filter(|&callee| ix.func(callee).is_ok())
      .collect::<BTreeSet<usize>>();
   let targets = |start: usize| {
      let mut calls = ix
         .func(start)
         .map_or_else(|_| Vec::new(), |func| func.calls());
      calls.retain(|&callee| callee != start && ix.func(callee).is_ok());
      calls.sort_unstable();
      calls.dedup();
      calls
   };

   let mut queue = roots.iter().map(|&root| (root, 0)).collect::<VecDeque<_>>();
   let mut visited = roots.into_iter().collect::<HashSet<usize>>();
   let mut edges = Vec::new();
   while let Some((func, depth)) = queue.pop_front() {
      if depth >= DEPTH || visited.len() > VISITS {
         continue;
      }
      for callee in targets(func) {
         if notifies(ix, callee) {
            edges.push((func, callee));
         } else if visited.insert(callee) {
            queue.push_back((callee, depth + 1));
         }
      }
   }
   let notifiers = edges
      .iter()
      .map(|&(_, callee)| callee)
      .collect::<BTreeSet<_>>();
   let notify = one(
      "on_next_frame_notify",
      &notifiers.into_iter().collect::<Vec<_>>(),
   )?;
   let parents = edges
      .iter()
      .filter(|&&(_, callee)| callee == notify)
      .map(|&(parent, _)| parent)
      .collect::<HashSet<usize>>();
   let siblings = parents
      .iter()
      .flat_map(|&parent| targets(parent))
      .collect::<HashSet<usize>>();
   let frames = ix
      .func(notify)?
      .callers()
      .filter(|caller| {
         let calls = targets(caller.start);
         !parents.contains(&caller.start)
            && caller.size() <= 260
            && (3..=5).contains(&calls.len())
            && calls.contains(&notify)
            && calls.iter().all(|callee| siblings.contains(callee))
            && passes_window(ix, caller, notify)
      })
      .into_iter()
      .map(|caller| caller.start)
      .collect::<Vec<_>>();
   one("animation_frame", &frames)
}

fn passes_window(ix: &Index<'_>, func: &Func<'_>, notify: usize) -> bool {
   let Some(window) = ix.isa.arg(0) else {
      return false;
   };
   let mut passes = false;
   flow::follow(ix.isa, &func.steps(), window, |step, holds| {
      passes |= matches!(step.op, Op::Call(to) | Op::Jump(to) if to == notify) && holds(window);
   });
   passes
}

pub(super) fn notifies(ix: &Index<'_>, start: usize) -> bool {
   let (Some(size_arg), Some(align_arg)) = (ix.isa.arg(0), ix.isa.arg(1)) else {
      return false;
   };
   let Ok(func) = ix.func(start) else {
      return false;
   };
   if !(80..=640).contains(&func.size()) {
      return false;
   }
   let steps = func.flat_steps();
   let mut boxes = false;
   walk(ix.isa, &steps, |_, step, regs| {
      boxes |= matches!(step.op, Op::Call(_))
         && regs[usize::from(size_arg)] == Val::Imm(12)
         && regs[usize::from(align_arg)] == Val::Imm(4);
   });
   let indirect = |step: &Step| {
      match step.native {
         Native::X86(Mnemonic::Call) => {
            ix.image
               .read(step.at, usize::from(step.len))
               .is_some_and(|code| {
                  let insn = Decoder::with_ip(64, code, step.at as u64, 0).decode();
                  insn.flow_control() == FlowControl::IndirectCall
               })
         },
         Native::Arm64(Insn::Blr { .. }) => true,
         _ => false,
      }
   };
   boxes && steps.iter().any(indirect)
}
