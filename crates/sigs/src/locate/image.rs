use std::collections::HashMap;

use phoenix_hook::{
   arm64::Insn,
   image::Image,
};

use crate::{
   Found,
   index::{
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
      },
   },
   locate::gpui::AppBorrow,
};

const MIN_PATH_SITES: usize = 8;

const MIN_ANY_SITES: usize = 1;

const MAX_PATH: usize = 200;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ImgBuilders {
   pub new:       usize,
   pub into_any:  usize,
   pub size:      usize,
   pub style_box: usize,
   #[serde(default)]
   pub takes_cx:  bool,
   #[serde(default)]
   pub fit:       Option<usize>,
}

#[cfg(desktop_locators)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum ForgetMedia {
   Whole(usize),
   Inlined(ForgetSteps),
}

#[cfg(desktop_locators)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct ForgetSteps {
   pub decoded:   usize,
   pub empty_set: Option<usize>,
   pub fill:      usize,
   pub fetched:   usize,
   pub tell:      usize,
   pub drop_set:  usize,
}

#[cfg(desktop_locators)]
pub fn forget_media(ix: &Index<'_>, app: &AppBorrow) -> Found<ForgetMedia> {
   const REACH: usize = 12;
   let arg = |index| ix.isa.arg(index).ok_or("no argument register");
   let (urls, count, cx) = (arg(0)?, arg(1)?, arg(2)?);
   let mut found = Vec::new();
   for task in ix.source("desktop-shared/src/media.rs").iter() {
      let steps = task.flat_steps();
      for (at, step) in steps.iter().enumerate() {
         if !matches!(step.native, Native::X86(iced_x86::Mnemonic::Inc)) {
            continue;
         }
         let Some((owner, offset, 8)) = super::x86_memory(ix, step) else {
            continue;
         };
         if usize::try_from(offset) != Ok(app.update_depth) {
            continue;
         }
         let (mut list, mut length, mut given) = (None, None, false);
         let mut calls = Vec::new();
         for step in steps[at + 1..].iter().take(REACH) {
            match step.op {
               Op::Call(to) => calls.push(to),
               Op::Load { reg, base, offset, size: 8 } if calls.is_empty() && reg == urls => {
                  list = Some((base, offset));
               },
               Op::Load { reg, base, offset, size: 8 } if calls.is_empty() && reg == count => {
                  length = Some((base, offset - 8));
               },
               Op::Move { dst, src } if calls.is_empty() && dst == cx => given = src == owner,
               _ => {},
            }
         }
         if let [forget, finish, ..] = calls[..]
            && given
            && list.is_some()
            && list == length
            && finish == app.finish_update
         {
            found.push(ForgetMedia::Whole(forget));
         } else {
            found.extend(forget_steps(ix, &steps, at, owner, app).map(ForgetMedia::Inlined));
         }
      }
   }
   found.sort_unstable();
   found.dedup();
   match found[..] {
      [forget] => Ok(forget),
      _ => Err(format!("{} functions forget loaded media", found.len())),
   }
}

#[cfg(desktop_locators)]
#[derive(Clone, Copy)]
enum Kept {
   Reg(Reg),
   Slot(Reg, isize),
}

#[cfg(desktop_locators)]
fn forget_steps(
   ix: &Index<'_>,
   steps: &[Step],
   entered: usize,
   owner: Reg,
   app: &AppBorrow,
) -> Option<ForgetSteps> {
   const BEFORE: usize = 8;
   const REACH: usize = 64;
   let (first, second, third) = (ix.isa.arg(0)?, ix.isa.arg(1)?, ix.isa.arg(2)?);
   let moved_to = steps[entered.saturating_sub(BEFORE)..entered]
      .iter()
      .rev()
      .find_map(|step| match step.op {
         Op::Move { dst, src } if src == owner => Some(Kept::Reg(dst)),
         _ => None,
      });
   let window = entered..steps.len().min(entered + REACH);
   let framed = super::regs_of(ix, &steps[..window.end]);
   let steps = &steps[window.clone()];
   let spilled = steps.iter().skip(1).take(BEFORE).find_map(|step| match step.op {
      Op::Store {
         value: Value::Reg(value),
         base,
         offset,
         size: 8,
      } if value == owner && base != owner => Some(Kept::Slot(base, offset)),
      _ => None,
   });
   let local = super::regs_of(ix, steps);
   let calls = steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| match step.op {
         Op::Call(to) => Some((at, to)),
         _ => None,
      })
      .collect::<Vec<_>>();
   let last = calls.iter().position(|&(_, to)| to == app.finish_update)?;
   let (&(decoded_at, decoded), seed_at, rest) = match &calls[..=last] {
      [decoded, rest @ ..] if rest.len() == 5 => (decoded, None, rest),
      [decoded, (seed, _), rest @ ..] if rest.len() == 5 => (decoded, Some(*seed), rest),
      _ => return None,
   };
   let &[
      (fill_at, fill),
      (fetched_at, fetched),
      (tell_at, tell),
      (drop_at, drop_set),
      (finish_at, _),
   ] = rest
   else {
      return None;
   };
   let on_stack = |regs: &[flow::Regs], at: usize| match regs[at][usize::from(first)] {
      Val::Stack(slot) => Some(slot),
      _ => None,
   };
   let regs = if on_stack(&local, fill_at).is_some() {
      &local[..]
   } else {
      &framed[window]
   };
   let stack = |at: usize| on_stack(regs, at);
   let set = stack(fill_at)?;
   let moved = stack(fetched_at)?;
   let hands = |to: usize, arg: Reg, value: Kept| {
      steps[..to]
         .iter()
         .rev()
         .find(|step| step.writes & 1 << arg != 0)
         .is_some_and(|step| {
            match value {
               Kept::Reg(src) => step.op == Op::Move { dst: arg, src },
               Kept::Slot(base, offset) => {
                  step.op
                     == Op::Load {
                        reg: arg,
                        base,
                        offset,
                        size: 8,
                     }
               },
            }
         })
   };
   let overwritten = |kept: Kept, upto: usize| match kept {
      Kept::Reg(reg) => steps[..upto].iter().any(|step| step.writes & 1 << reg != 0),
      Kept::Slot(base, offset) => {
         steps[1..upto].iter().any(|step| {
            step.writes & 1 << base != 0
               || matches!(step.op, Op::Store { base: to, offset: at, value, .. }
                  if to == base && at == offset && value != Value::Reg(owner))
         })
      },
   };
   let fits = |kept: Kept| {
      hands(fetched_at, second, kept)
         && hands(tell_at, second, kept)
         && hands(finish_at, first, kept)
         && !overwritten(kept, finish_at)
   };
   let mut held = HashMap::<Reg, (Reg, isize)>::new();
   for step in &steps[..decoded_at] {
      let origin = match step.op {
         Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } => Some((reg, (base, offset))),
         Op::Move { dst, src } => held.get(&src).map(|&from| (dst, from)),
         _ => None,
      };
      held.retain(|&reg, _| step.writes & 1 << reg == 0);
      held.extend(origin);
   }
   let list = held.get(&first)?;
   let length = held.get(&second)?;
   if stack(tell_at)? != moved
      || stack(drop_at)? != moved
      || (list.0, list.1 + 8) != *length
      || !hands(decoded_at, third, Kept::Reg(owner))
      || ![moved_to, spilled].into_iter().flatten().any(fits)
   {
      return None;
   }
   let empty_set = match seed_at {
      Some(seed_at) => Some(empty_set(ix, &steps[seed_at..fill_at], &regs[seed_at..fill_at], set)?),
      None => None,
   };
   Some(ForgetSteps {
      decoded,
      empty_set,
      fill,
      fetched,
      tell,
      drop_set,
   })
}

#[cfg(desktop_locators)]
fn empty_set(ix: &Index<'_>, steps: &[Step], regs: &[flow::Regs], set: isize) -> Option<usize> {
   const KEYS: isize = 0x20;
   let keyed = steps
      .iter()
      .zip(regs)
      .filter_map(|(step, regs)| match step.op {
         Op::Store {
            base,
            offset,
            size: 8,
            ..
         } => match regs[usize::from(base)] {
            Val::Stack(slot) => Some(slot + offset - set),
            _ => None,
         },
         _ => None,
      })
      .collect::<Vec<_>>();
   if keyed != [KEYS, KEYS + 8] {
      return None;
   }
   let mut blank = steps
      .iter()
      .filter_map(|step| match step.op {
         Op::Global {
            target,
            store: false,
         }
         | Op::VecGlobal { target, .. } => Some(target),
         _ => None,
      })
      .collect::<Vec<_>>();
   blank.sort_unstable();
   let &[empty_set, rest] = blank.as_slice() else {
      return None;
   };
   let group = ix.image.read_usize(empty_set)?;
   (rest == empty_set + 0x10
      && ix.image.read(group, 0x10) == Some(&[0xFF; 0x10][..])
      && ix.image.read(empty_set + 8, 0x18) == Some(&[0; 0x18][..]))
   .then_some(empty_set)
}

pub fn img_builders(ix: &Index<'_>, interactivity: usize) -> Found<ImgBuilders> {
   let isa = ix.isa;
   let out = isa.slot().ok_or("no return slot register")?;
   let ptr = isa.slot_arg(0).ok_or("no first argument register")?;
   let second = isa.slot_arg(1).ok_or("no second argument register")?;
   let (new, callers) = img_new(ix, interactivity)?;

   let mut votes = HashMap::<usize, usize>::new();
   let mut boxes = HashMap::<usize, usize>::new();
   let mut takers = Vec::new();
   for caller in callers {
      let steps = ix.func(caller)?.flat_steps();
      let mut held = Vec::<isize>::new();
      let mut ended = Vec::new();
      let mut loaded = Vec::<(Reg, usize)>::new();
      flow::walk(isa, &steps, |_, step, regs| {
         if let Op::Store { base, .. } | Op::StorePair { base, .. } = step.op
            && let Some(at) = loaded.iter().position(|&(reg, _)| reg == base)
         {
            *boxes.entry(loaded.swap_remove(at).1).or_default() += 1;
         }
         if matches!(step.op, Op::Call(_)) {
            loaded.clear();
         }
         loaded.retain(|&(reg, _)| step.writes & 1 << reg == 0);
         if let Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } = step.op
            && let Val::Stack(at) = regs[usize::from(base)]
         {
            loaded.extend(held.iter().find_map(|&slot| {
               let field = usize::try_from(at + offset - slot).ok()?;
               (0x100..0x800).contains(&field).then_some((reg, field))
            }));
         }
         if let Op::Store { base, offset, .. } | Op::StorePair { base, offset, .. } = step.op
            && let Val::Stack(at) = regs[usize::from(base)]
         {
            held.retain(|&slot| slot != at + offset);
         }
         let Op::Call(callee) = step.op else {
            return;
         };
         match (regs[usize::from(out)], regs[usize::from(ptr)]) {
            (Val::Stack(slot), _) if callee == new => held.push(slot),
            (Val::Stack(slot), Val::Stack(from)) if held.contains(&from) => held.push(slot),
            (Val::Stack(slot), _) if isa.arg(0) != Some(out) => held.retain(|&at| at != slot),
            (Val::Stack(_), _) => {},
            (_, Val::Stack(from)) if held.contains(&from) => ended.push(callee),
            _ => {},
         }
         if let Val::Stack(from) = regs[usize::from(second)]
            && held.contains(&from)
         {
            takers.push(callee);
         }
      });
      ended.sort_unstable();
      ended.dedup();
      for callee in ended {
         if copies_element(ix, callee, interactivity).is_some() {
            *votes.entry(callee).or_default() += 1;
         }
      }
   }
   if votes.is_empty() {
      takers.sort_unstable();
      takers.dedup();
      for into_any in takers
         .into_iter()
         .filter_map(|taker| inlined_into_any(ix, taker, interactivity))
      {
         *votes.entry(into_any).or_default() += 1;
      }
   }
   let mut ranked = votes.into_iter().collect::<Vec<_>>();
   ranked.sort_unstable_by_key(|&(_, count)| std::cmp::Reverse(count));
   let (into_any, count) = *ranked.first().ok_or("no caller moves the Img out")?;
   if count < MIN_ANY_SITES || ranked.get(1).is_some_and(|&(_, next)| next == count) {
      return Err(format!("Img::into_any_element votes: {ranked:x?}"));
   }
   let size = copies_element(ix, into_any, interactivity).ok_or("Img size not found")?;
   let mut box_votes = boxes
      .into_iter()
      .filter(|&(offset, _)| offset + 8 <= size)
      .collect::<Vec<_>>();
   box_votes.sort_unstable_by_key(|&(_, count)| std::cmp::Reverse(count));
   let svg_box = super::svg::svg_builders(ix).ok().map(|svg| svg.style_box);
   let style_box = match box_votes[..] {
      [(offset, _)] => offset,
      _ if let Some(offset) = svg_box.filter(|svg| box_votes.iter().any(|&(offset, _)| offset == *svg)) => offset,
      [(offset, count), (_, next), ..] if count > 2 * next => offset,
      _ => return Err(format!("Img style box votes: {box_votes:x?}")),
   };
   Ok(ImgBuilders {
      new,
      into_any,
      size,
      style_box,
      takes_cx: takes_cx(ix, new)?,
      fit: fit(ix, new, interactivity, size),
   })
}

fn fit(ix: &Index<'_>, new: usize, interactivity: usize, size: usize) -> Option<usize> {
   const CONTAIN: u64 = 1;
   let isa = ix.isa;
   let mut starts = Vec::new();
   let mut ones = Vec::new();
   flow::walk(isa, &ix.func(new).ok()?.flat_steps(), |_, step, regs| {
      let reg = |index: usize| isa.arg(index).map(|reg| regs[usize::from(reg)]);
      match step.op {
         Op::Call(_) | Op::Other if reg(2) == Some(Val::Imm(interactivity as u64)) => {
            if let Some(Val::Stack(at)) = reg(0) {
               starts.push(at);
            }
         },
         Op::Store { base, offset, value, size: width @ (1 | 2) } => {
            let one = match value {
               Value::Imm(value) => value == CONTAIN,
               Value::Reg(reg) => regs[usize::from(reg)] == Val::Imm(CONTAIN),
            };
            if one && let Val::Stack(at) = regs[usize::from(base)] {
               ones.push((at + offset, width));
            }
         },
         _ => {},
      }
   });
   let mut found = starts
      .iter()
      .flat_map(|start| ones.iter().map(move |(at, _)| at - start))
      .filter_map(|field| usize::try_from(field).ok())
      .filter(|field| (interactivity..size).contains(field))
      .collect::<Vec<_>>();
   found.sort_unstable();
   found.dedup();
   match found[..] {
      [field] => Some(field),
      _ => None,
   }
}

fn copies_element(ix: &Index<'_>, callee: usize, interactivity: usize) -> Option<usize> {
   let isa = ix.isa;
   let ptr = isa.slot_arg(0)?;
   let head = ix.func(callee).ok()?.head(16);
   let mut size = None;
   let mut handed_on = false;
   flow::walk(isa, &head, |_, step, regs| {
      match step.op {
         Op::Imm { reg, value } if Some(reg) == isa.arg(2) && size.is_none() => {
            size = usize::try_from(value).ok();
         },
         Op::Call(_) if size.is_some() => {
            handed_on |= matches!(regs[usize::from(ptr)], Val::Stack(_));
         },
         _ => {},
      }
   });
   size.filter(|size| handed_on && (interactivity..interactivity + 0x400).contains(size))
}

fn inlined_into_any(ix: &Index<'_>, taker: usize, interactivity: usize) -> Option<usize> {
   let isa = ix.isa;
   let (len, ptr) = (isa.arg(2)?, isa.slot_arg(0)?);
   let mut size = None;
   let mut copied = false;
   let mut inner = None;
   flow::walk(isa, &ix.func(taker).ok()?.head(24), |_, step, regs| {
      match step.op {
         Op::Imm { reg, value } if reg == len => size = usize::try_from(value).ok(),
         Op::Call(callee)
            if inner.is_none() && matches!(regs[usize::from(ptr)], Val::Stack(_)) =>
         {
            if copied {
               inner = Some(callee);
            }
            copied |= size.is_some();
         },
         _ => {},
      }
   });
   let (inner, size) = (inner?, size?);
   let mut found = ix
      .func(inner)
      .ok()?
      .callers()
      .into_iter()
      .map(|func| func.start)
      .filter(|&start| {
         start != taker
            && copies_element(ix, start, interactivity) == Some(size)
            && ix
               .func(start)
               .is_ok_and(|func| func.head(16).iter().any(|step| step.op == Op::Call(inner)))
      });
   let first = found.next()?;
   found.next().is_none().then_some(first)
}

fn takes_cx(ix: &Index<'_>, new: usize) -> Found<bool> {
   let cx = ix.isa.slot_arg(2).ok_or("no third argument register")?;
   Ok(reads_before_writing(
      ix.isa,
      Some(ix.image),
      &ix.func(new)?.flat_steps(),
      cx,
   ))
}

fn reads_before_writing(isa: Isa, image: Option<&Image<'_>>, steps: &[Step], reg: Reg) -> bool {
   for (index, step) in steps.iter().enumerate() {
      let reads = match step.op {
         Op::Move { src, .. } => src == reg,
         Op::Cmp { reg: tested, .. } => tested == reg,
         Op::Load { base, .. }
         | Op::LoadPair { base, .. }
         | Op::Offset { base, .. }
         | Op::CmpMem { base, .. }
         | Op::TestMem { base, .. }
         | Op::Atomic { base, .. }
         | Op::VecLoad { base, .. }
         | Op::VecStore { base, .. }
         | Op::VecLoadPair { base, .. }
         | Op::VecStorePair { base, .. } => base == reg,
         Op::LoadIndexed { base, index, .. } => base == reg || index == reg,
         Op::Store { value, base, .. } => base == reg || value == Value::Reg(reg),
         Op::StorePair { values, base, .. } => base == reg || values.contains(&reg),
         Op::Branch(_) => {
            matches!(
               step.native,
               Native::Arm64(Insn::Cbz { rt, .. } | Insn::Tbz { rt, .. }) if rt == reg
            )
         },
         Op::Other => {
            step.writeback.is_some_and(|(base, _)| base == reg)
               || image
                  .and_then(|img| x86_reads_reg(img, step, reg))
                  .unwrap_or_else(|| step.writes & 1 << reg != 0)
         },
         Op::Call(_)
         | Op::Jump(_)
         | Op::Addr { .. }
         | Op::Global { .. }
         | Op::VecGlobal { .. }
         | Op::Imm { .. }
         | Op::Ret => false,
      };
      if reads {
         return true;
      }
      if step.writes & 1 << reg != 0
         || (flow::calls(step) && !flow::probes_stack(isa, steps, index))
      {
         return false;
      }
   }
   false
}

fn x86_reads_reg(image: &Image<'_>, step: &Step, reg: Reg) -> Option<bool> {
   if !matches!(step.native, Native::X86(_)) {
      return None;
   }
   let code = image.read(step.at, usize::from(step.len))?;
   Some(x86_bytes_read_reg(code, step.at as u64, reg))
}

fn x86_bytes_read_reg(code: &[u8], ip: u64, reg: Reg) -> bool {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      InstructionInfoFactory,
      InstructionInfoOptions,
      OpAccess,
   };

   let insn = Decoder::with_ip(64, code, ip, DecoderOptions::NONE).decode();
   if insn.is_invalid() {
      return false;
   }
   let mut factory = InstructionInfoFactory::new();
   factory
      .info_options(&insn, InstructionInfoOptions::NO_MEMORY_USAGE)
      .used_registers()
      .iter()
      .any(|used| {
         matches!(
            used.access(),
            OpAccess::Read | OpAccess::CondRead | OpAccess::ReadWrite | OpAccess::ReadCondWrite
         ) && {
            let full = used.register().full_register();
            full.is_gpr64() && u8::try_from(full.number()) == Ok(reg)
         }
      })
}

fn img_new(ix: &Index<'_>, interactivity: usize) -> Found<(usize, Vec<usize>)> {
   let isa = ix.isa;
   let ptr = isa.slot_arg(0).ok_or("no first argument register")?;
   let len = isa.slot_arg(1).ok_or("no second argument register")?;
   let asset_path = |target: usize, size: u64| {
      let Ok(size) = usize::try_from(size) else {
         return false;
      };
      (5..=MAX_PATH).contains(&size)
         && ix.image.read(target, size).is_some_and(|path| {
            (path.ends_with(b".svg") || path.ends_with(b".png"))
               && path
                  .iter()
                  .all(|byte| byte.is_ascii_alphanumeric() || b"/._-".contains(byte))
         })
   };
   let mut path_sites = HashMap::<usize, Vec<usize>>::new();
   for needle in [&b".svg"[..], b".png"] {
      for func in ix.literal(needle).iter() {
         let steps = func.flat_steps();
         flow::walk(isa, &steps, |_, step, regs| {
            if let Op::Call(callee) = step.op
               && let (Val::Addr(target), Val::Imm(size)) =
                  (regs[usize::from(ptr)], regs[usize::from(len)])
               && asset_path(target, size)
            {
               path_sites.entry(callee).or_default().push(func.start);
            }
         });
      }
   }
   let copies_interactivity = |callee: usize| {
      ix.func(callee).is_ok_and(|func| {
         func.steps().iter().any(|step| {
            matches!(step.op, Op::Imm { reg, value }
               if Some(reg) == isa.arg(2) && value == interactivity as u64)
         })
      })
   };
   path_sites
      .into_iter()
      .map(|(callee, mut callers)| {
         callers.sort_unstable();
         callers.dedup();
         (callee, callers)
      })
      .filter(|(callee, callers)| callers.len() >= MIN_PATH_SITES && copies_interactivity(*callee))
      .max_by_key(|(_, callers)| callers.len())
      .ok_or_else(|| "no element builder takes asset paths".to_owned())
}

#[cfg(test)]
mod tests {
   use phoenix_hook::arm64::Insn;

   use super::{
      reads_before_writing,
      x86_bytes_read_reg,
   };
   use crate::index::{
      Isa,
      Native,
      Op,
      Step,
      Value,
   };

   const X2: u8 = 2;
   const R9: u8 = 9;
   const WIN64: Isa = Isa::X86_64 { win64: true };

   fn step(op: Op, writes: u32) -> Step {
      Step {
         at: 0,
         len: 4,
         op,
         writeback: None,
         writes,
         native: Native::Thumb(0),
      }
   }

   #[test]
   fn an_argument_saved_before_a_call_is_read() {
      let pair = step(
         Op::StorePair {
            values: [X2, 30],
            base:   31,
            offset: -16,
            size:   8,
         },
         0,
      );
      assert!(reads_before_writing(
         Isa::Aarch64,
         None,
         &[pair, step(Op::Call(0x1000), 0)],
         X2
      ));
      let moved = step(Op::Move { dst: 1, src: R9 }, 1 << 1);
      assert!(reads_before_writing(
         WIN64,
         None,
         &[moved, step(Op::Call(0x1000), 0)],
         R9
      ));
      let stored = step(
         Op::Store {
            value:  Value::Reg(X2),
            base:   31,
            offset: 8,
            size:   8,
         },
         0,
      );
      assert!(reads_before_writing(Isa::Aarch64, None, &[stored], X2));
   }

   #[test]
   fn every_use_of_the_argument_counts() {
      let call = || step(Op::Call(0x1000), 0);
      let uses = [
         Op::LoadPair {
            regs:   [0, 1],
            base:   X2,
            offset: 0,
            size:   8,
         },
         Op::LoadIndexed {
            reg:    0,
            base:   X2,
            index:  1,
            scale:  8,
            offset: 0,
            size:   8,
         },
         Op::LoadIndexed {
            reg:    0,
            base:   1,
            index:  X2,
            scale:  8,
            offset: 0,
            size:   8,
         },
         Op::Cmp { reg: X2, value: 0 },
         Op::CmpMem {
            base:   X2,
            offset: 8,
            size:   8,
            value:  0,
         },
         Op::TestMem {
            base:   X2,
            offset: 0,
            size:   1,
            value:  1,
         },
         Op::Atomic { base: X2, offset: 0 },
      ];
      for op in uses {
         assert!(
            reads_before_writing(Isa::Aarch64, None, &[step(op, 0), call()], X2),
            "{op:?}"
         );
      }
      let mut cbz = step(Op::Branch(0x2000), 0);
      cbz.native = Native::Arm64(Insn::Cbz {
         rt:      X2,
         nonzero: false,
         target:  0x2000,
      });
      assert!(reads_before_writing(Isa::Aarch64, None, &[cbz, call()], X2));
      let mut tbz = step(Op::Branch(0x2000), 0);
      tbz.native = Native::Arm64(Insn::Tbz {
         rt:      X2,
         bit:     0,
         nonzero: false,
         target:  0x2000,
      });
      assert!(reads_before_writing(Isa::Aarch64, None, &[tbz, call()], X2));
      assert!(reads_before_writing(
         Isa::Aarch64,
         None,
         &[step(Op::Other, 1 << X2), call()],
         X2
      ));
   }

   #[test]
   fn stack_probe_does_not_hide_a_later_read() {
      let win_steps = [
         step(
            Op::Imm {
               reg:   0,
               value: 0x1698,
            },
            1 << 0,
         ),
         step(Op::Call(0x9000), 0),
         step(Op::Move { dst: 1, src: R9 }, 1 << 1),
      ];
      assert!(reads_before_writing(WIN64, None, &win_steps, R9));
      let arm_steps = [
         step(
            Op::Imm {
               reg:   15,
               value: 0x100,
            },
            1 << 15,
         ),
         step(Op::Call(0x9000), 0),
         step(Op::Move { dst: 0, src: X2 }, 1 << 0),
      ];
      assert!(reads_before_writing(Isa::Aarch64, None, &arm_steps, X2));
   }

   #[test]
   fn x86_other_operands_are_decoded() {
      assert!(x86_bytes_read_reg(&[0x49, 0x8D, 0x04, 0xD1], 0x1000, R9));
      assert!(!x86_bytes_read_reg(&[0x49, 0x8D, 0x04, 0xD1], 0x1000, 8));
      assert!(x86_bytes_read_reg(&[0x4D, 0x85, 0xC9], 0x1000, R9));
      assert!(!x86_bytes_read_reg(&[0x41, 0x59], 0x1000, R9));
   }

   #[test]
   fn an_argument_overwritten_or_passed_over_is_not_read() {
      let overwritten = step(Op::Imm { reg: X2, value: 0 }, 1 << X2);
      assert!(!reads_before_writing(
         Isa::Aarch64,
         None,
         &[overwritten, step(Op::Move { dst: 1, src: X2 }, 1 << 1)],
         X2
      ));
      assert!(!reads_before_writing(
         Isa::Aarch64,
         None,
         &[step(Op::Call(0x1000), 0)],
         X2
      ));
      let loaded = step(
         Op::Load {
            reg:    X2,
            base:   0,
            offset: 0,
            size:   8,
         },
         1 << X2,
      );
      assert!(!reads_before_writing(
         Isa::Aarch64,
         None,
         &[loaded, step(Op::Call(0x1000), 0)],
         X2
      ));
      let addressed = step(Op::Addr { reg: X2, target: 0x2000 }, 1 << X2);
      assert!(!reads_before_writing(Isa::Aarch64, None, &[addressed], X2));
   }
}
