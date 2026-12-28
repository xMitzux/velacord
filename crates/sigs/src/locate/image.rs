use std::collections::HashMap;

use phoenix_hook::{
   arm64::Insn,
   image::Image,
};

use crate::{
   Found,
   index::{
      Body,
      Func,
      Index,
      Isa,
      Native,
      Op,
      Place,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
   },
   locate::{
      gpui::AppBorrow,
      parts::Element,
      terms::gpr,
   },
   pick::Pick,
};

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ImgBuilders {
   pub element:   Element,
   pub style:     usize,
   pub takes_app: bool,
   pub fit:       Option<usize>,
}

#[cfg(desktop_locators)]
#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum ForgetMedia {
   Whole(usize),
   Inlined(ForgetSteps),
}

#[cfg(desktop_locators)]
#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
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
         let Some(Place {
            base: owner,
            offset,
            size: 8,
         }) = ix.changed(step)
         else {
            continue;
         };
         if usize::try_from(offset) != Ok(app.depth) {
            continue;
         }
         let (mut list, mut length, mut given) = (None, None, false);
         let mut calls = Vec::new();
         for step in steps[at + 1..].iter().take(REACH) {
            match step.op {
               Op::Call(to) => calls.push(to),
               Op::Load {
                  reg,
                  base,
                  offset,
                  size: 8,
               } if calls.is_empty() && reg == urls => {
                  list = Some((base, offset));
               },
               Op::Load {
                  reg,
                  base,
                  offset,
                  size: 8,
               } if calls.is_empty() && reg == count => {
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
            && finish == app.finish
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
      .find_map(|step| {
         match step.op {
            Op::Move { dst, src } if src == owner => Some(Kept::Reg(dst)),
            _ => None,
         }
      });
   let window = entered..steps.len().min(entered + REACH);
   let framed = Body::new(ix, steps[..window.end].to_vec()).regs;
   let steps = &steps[window.clone()];
   let spilled = steps.iter().skip(1).take(BEFORE).find_map(|step| {
      match step.op {
         Op::Store {
            value: Value::Reg(value),
            base,
            offset,
            size: 8,
         } if value == owner && base != owner => Some(Kept::Slot(base, offset)),
         _ => None,
      }
   });
   let local = Body::new(ix, steps.to_vec()).regs;
   let calls = steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         match step.op {
            Op::Call(to) => Some((at, to)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let last = calls.iter().position(|&(_, to)| to == app.finish)?;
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
   let on_stack = |regs: &[flow::Regs], at: usize| {
      match regs[at][usize::from(first)] {
         Val::Stack(slot) => Some(slot),
         _ => None,
      }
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
   let overwritten = |kept: Kept, upto: usize| {
      match kept {
         Kept::Reg(reg) => steps[..upto].iter().any(|step| step.writes & 1 << reg != 0),
         Kept::Slot(base, offset) => {
            steps[1..upto].iter().any(|step| {
               step.writes & 1 << base != 0
                  || matches!(step.op, Op::Store { base: to, offset: at, value, .. }
                  if to == base && at == offset && value != Value::Reg(owner))
            })
         },
      }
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
   let count = held.get(&second)?;
   if stack(tell_at)? != moved
      || stack(drop_at)? != moved
      || (list.0, list.1 + 8) != *count
      || !hands(decoded_at, third, Kept::Reg(owner))
      || ![moved_to, spilled].into_iter().flatten().any(fits)
   {
      return None;
   }
   let empty_set = match seed_at {
      Some(seed_at) => {
         Some(empty_set(
            ix,
            &steps[seed_at..fill_at],
            &regs[seed_at..fill_at],
            set,
         )?)
      },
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
      .filter_map(|(step, regs)| {
         match step.op {
            Op::Store {
               base,
               offset,
               size: 8,
               ..
            } => {
               match regs[usize::from(base)] {
                  Val::Stack(slot) => Some(slot + offset - set),
                  _ => None,
               }
            },
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   if keyed != [KEYS, KEYS + 8] {
      return None;
   }
   let mut blank = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Global {
               target,
               store: false,
            }
            | Op::VecGlobal { target, .. } => Some(target),
            _ => None,
         }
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
   let (new, callers) = image_new(ix, interactivity)?;
   let journeys = callers
      .into_iter()
      .map(|caller| Ok(Journey::of(&ix.func(caller)?, new)))
      .collect::<Found<Vec<_>>>()?;
   let sized =
      |callee: usize| Some(callee).filter(|&at| element_size(ix, at, interactivity).is_some());
   let ends = journeys
      .iter()
      .flat_map(|journey| journey.ends.iter().copied().settled());
   let mut into_any = ends.filter_map(sized).collect::<Vec<_>>();
   if into_any.is_empty() {
      let takers = journeys
         .iter()
         .flat_map(|journey| journey.takers.iter().copied())
         .settled();
      let inlined = takers
         .into_iter()
         .filter_map(|taker| outlined_twin(ix, taker, interactivity));
      into_any.extend(inlined);
   }
   let into_any = into_any.into_iter().leading("Img::into_any_element", 1)?;
   let bytes = element_size(ix, into_any, interactivity).ok_or("Img size not found")?;
   let boxes = journeys.into_iter().flat_map(|journey| journey.boxes);
   Ok(ImgBuilders {
      element:   Element {
         make: new,
         finish: into_any,
         bytes,
      },
      style:     style_box(ix, &boxes.filter(|&field| field + 8 <= bytes).tally())?,
      takes_app: takes_cx(ix, new)?,
      fit:       fit(ix, new, interactivity, bytes),
   })
}

fn style_box(ix: &Index<'_>, votes: &[(usize, usize)]) -> Found<usize> {
   let svg = super::svg::svg_builders(ix).map(|svg| svg.style);
   let named = votes.iter().find(|&&(_, field)| Ok(field) == svg);
   match (votes, named) {
      (&[(_, only)], _) => Ok(only),
      (_, Some(&(_, same))) => Ok(same),
      (&[(most, field), (next, _), ..], _) if most > 2 * next => Ok(field),
      _ => Err(format!("Img style box votes: {votes:x?}")),
   }
}

const fn stacked(value: Val) -> Option<isize> {
   if let Val::Stack(at) = value {
      Some(at)
   } else {
      None
   }
}

#[derive(Default)]
struct Journey {
   boxes:  Vec<usize>,
   ends:   Vec<usize>,
   takers: Vec<usize>,
}

impl Journey {
   fn of(caller: &Func<'_>, new: usize) -> Self {
      const STYLE_FIELDS: std::ops::Range<usize> = 0x100..0x800;
      let isa = caller.index().isa;
      let body = caller.flat_body();
      let mut journey = Self::default();
      let mut images = Vec::<isize>::new();
      let mut pointers = HashMap::<Reg, usize>::new();
      for line in body.lines() {
         let on_stack = |place: Place| Some(stacked(line.reg(place.base))? + place.offset);
         let stored = line.op().stores().next().map(|(_, place)| place);
         journey
            .boxes
            .extend(stored.and_then(|place| pointers.remove(&place.base)));
         if line.op().callee().is_some() {
            pointers.clear();
         }
         pointers.retain(|&reg, _| !line.step.sets(reg));
         if let Some((reg, place)) = line.op().load()
            && place.size == 8
            && let Some(at) = on_stack(place)
         {
            let fields = images
               .iter()
               .filter_map(|image| usize::try_from(at - image).ok());
            let mut fields = fields.filter(|field| STYLE_FIELDS.contains(field));
            pointers.extend(fields.next().map(|field| (reg, field)));
         }
         if let Some(at) = stored.and_then(on_stack) {
            images.retain(|&image| image != at);
         }
         let Some(target) = line.op().callee() else {
            continue;
         };
         let moves = stacked(line.after_slot(0)).is_some_and(|from| images.contains(&from));
         match stacked(line.slot()) {
            Some(slot) if moves || target == new => images.push(slot),
            Some(slot) if isa.arg(0) != isa.slot() => images.retain(|&image| image != slot),
            None if moves => journey.ends.push(target),
            _ => {},
         }
         if stacked(line.after_slot(1)).is_some_and(|from| images.contains(&from)) {
            journey.takers.push(target);
         }
      }
      journey
   }
}

fn fit(ix: &Index<'_>, new: usize, interactivity: usize, size: usize) -> Option<usize> {
   const CONTAIN: u64 = 1;
   let body = ix.func(new).ok()?.flat_body();
   let copied = Val::Imm(interactivity as u64);
   let (mut starts, mut ones) = (Vec::new(), Vec::new());
   for line in body.lines() {
      if matches!(line.op(), Op::Call(_) | Op::Other) && line.arg(2) == copied {
         starts.extend(stacked(line.arg(0)));
      }
      if let Some((value, place)) = line.op().store()
         && place.size <= 2
         && line.number(value) == Some(CONTAIN)
      {
         ones.extend(stacked(line.reg(place.base)).map(|at| at + place.offset));
      }
   }
   let fields = starts
      .iter()
      .flat_map(|start| ones.iter().map(move |one| one - start));
   let fields = fields.filter_map(|field| usize::try_from(field).ok());
   fields
      .filter(|field| (interactivity..size).contains(field))
      .settled()
      .into_iter()
      .lone()
}

fn element_size(ix: &Index<'_>, callee: usize, interactivity: usize) -> Option<usize> {
   const HEAD: usize = 16;
   const LARGEST_EXTRA: usize = 0x400;
   let len = ix.isa.arg(2)?;
   let body = Body::new(ix, ix.func(callee).ok()?.head(HEAD));
   let mut constants = body
      .lines()
      .filter_map(|line| Some((line.at, line.op().constant()?)));
   let (set, (_, size)) = constants.find(|&(_, (reg, _))| reg == len)?;
   let size = usize::try_from(size).ok()?;
   let hands_on = body
      .calls()
      .any(|(line, _)| line.at > set && stacked(line.after_slot(0)).is_some());
   let fits = (interactivity..interactivity + LARGEST_EXTRA).contains(&size);
   (hands_on && fits).then_some(size)
}

fn outlined_twin(ix: &Index<'_>, taker: usize, interactivity: usize) -> Option<usize> {
   const HEAD: usize = 24;
   const TWIN_HEAD: usize = 16;
   let len = ix.isa.arg(2)?;
   let body = Body::new(ix, ix.func(taker).ok()?.head(HEAD));
   let lens = body.lines().filter_map(|line| {
      let (_, value) = line.op().constant().filter(|&(reg, _)| reg == len)?;
      Some((line.at, usize::try_from(value).ok()?))
   });
   let lens = lens.collect::<Vec<_>>();
   let (&(first, _), &(_, size)) = (lens.first()?, lens.last()?);
   let mut handed = body
      .calls()
      .filter(|(line, _)| line.at > first && stacked(line.after_slot(0)).is_some());
   let (_, inner) = handed.nth(1)?;
   let twins = ix.func(inner).ok()?.callers().into_iter().filter(|func| {
      func.start != taker
         && element_size(ix, func.start, interactivity) == Some(size)
         && func
            .head(TWIN_HEAD)
            .iter()
            .any(|step| step.op == Op::Call(inner))
   });
   twins.lone().map(|twin| twin.start)
}

fn image_new(ix: &Index<'_>, interactivity: usize) -> Found<(usize, Vec<usize>)> {
   const LEAST_USERS: usize = 8;
   let paths = [&b".svg"[..], b".png"]
      .into_iter()
      .flat_map(|end| ix.literal(end));
   let sites = paths.flat_map(|user| {
      let body = user.flat_body();
      let calls = body
         .calls()
         .filter(|(line, _)| is_asset_path(ix, line.after_slot(0), line.after_slot(1)));
      calls
         .map(|(_, callee)| (callee, user.start))
         .collect::<Vec<_>>()
   });
   let sites = sites.settled();
   let copies_interactivity = |callee: usize| {
      let copied = ix.isa.arg(2).map(|len| (len, interactivity as u64));
      let func = ix.func(callee);
      func.is_ok_and(|func| copied.is_some() && func.has(|op| op.constant() == copied))
   };
   let builders = sites
      .chunk_by(|one, other| one.0 == other.0)
      .filter(|users| users.len() >= LEAST_USERS && copies_interactivity(users[0].0));
   let users = builders
      .max_by_key(|users| users.len())
      .ok_or("no element builder takes asset paths")?;
   Ok((users[0].0, users.iter().map(|&(_, user)| user).collect()))
}

fn is_asset_path(ix: &Index<'_>, text: Val, len: Val) -> bool {
   const LENS: std::ops::RangeInclusive<u64> = 5..=200;
   let (Val::Addr(at), Val::Imm(len)) = (text, len) else {
      return false;
   };
   let path = usize::try_from(len).ok().filter(|_| LENS.contains(&len));
   path
      .and_then(|len| ix.image.read(at, len))
      .is_some_and(|path| {
         let plain = |byte: &u8| byte.is_ascii_alphanumeric() || b"/._-".contains(byte);
         (path.ends_with(b".svg") || path.ends_with(b".png")) && path.iter().all(plain)
      })
}

fn takes_cx(ix: &Index<'_>, new: usize) -> Found<bool> {
   let cx = ix.isa.takes_after_slot(2)?;
   let steps = ix.func(new)?.flat_steps();
   Ok(reads_before_writing(ix.isa, Some(ix.image), &steps, cx))
}

fn reads_before_writing(isa: Isa, image: Option<&Image<'_>>, steps: &[Step], reg: Reg) -> bool {
   let ends = |at: usize, step: &Step| {
      step.sets(reg) || flow::calls(step) && !flow::probes_stack(isa, steps, at)
   };
   let mut uses = steps.iter().enumerate().filter_map(|(at, step)| {
      let reads = reads(image, step, reg);
      (reads || ends(at, step)).then_some(reads)
   });
   uses.next() == Some(true)
}

fn reads(image: Option<&Image<'_>>, step: &Step, reg: Reg) -> bool {
   let named = match step.op {
      Op::Move { src, .. } => src == reg,
      Op::Cmp { reg: tested, .. } => tested == reg,
      Op::LoadIndexed { index, .. } => index == reg,
      Op::Branch(_) => {
         matches!(
            step.native,
            Native::Arm64(Insn::Cbz { rt, .. } | Insn::Tbz { rt, .. }) if rt == reg
         )
      },
      Op::Other => {
         let is_x86 = matches!(step.native, Native::X86(_));
         let code = image.filter(|_| is_x86);
         let code = code.and_then(|image| image.read(step.at, usize::from(step.len)));
         let read = code.map(|code| x86_bytes_read_reg(code, step.at as u64, reg));
         step.writeback.is_some_and(|(base, _)| base == reg)
            || read.unwrap_or_else(|| step.sets(reg))
      },
      _ => false,
   };
   let stored = step.op.stores().any(|(value, _)| value == Value::Reg(reg));
   named || stored || step.op.base() == Some(reg)
}

fn x86_bytes_read_reg(code: &[u8], ip: u64, reg: Reg) -> bool {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      InstructionInfoFactory,
      OpAccess::{
         CondRead,
         Read,
         ReadCondWrite,
         ReadWrite,
      },
   };
   let insn = Decoder::with_ip(64, code, ip, DecoderOptions::NONE).decode();
   let mut factory = InstructionInfoFactory::new();
   let used = factory.info(&insn).used_registers();
   let mut read = used
      .iter()
      .filter(|used| matches!(used.access(), Read | CondRead | ReadWrite | ReadCondWrite));
   !insn.is_invalid() && read.any(|used| gpr(used.register()) == Some(reg))
}

#[cfg(test)]
mod tests {
   use super::*;

   const THIRD: Reg = 2;
   const FOURTH: Reg = 9;
   const WINDOWS: Isa = Isa::X86_64 { win64: true };
   const CALL: Op = Op::Call(0x1000);

   fn plain(op: Op) -> Step {
      let writes = match op {
         Op::Imm { reg, .. } | Op::Addr { reg, .. } | Op::Load { reg, .. } => 1 << reg,
         Op::Move { dst, .. } => 1 << dst,
         _ => 0,
      };
      Step {
         at: 0,
         len: 4,
         op,
         writes,
         native: Native::Thumb(0),
         writeback: None,
      }
   }

   fn uses(isa: Isa, ops: &[Op], reg: Reg) -> bool {
      let steps = ops.iter().copied().map(plain).collect::<Vec<_>>();
      reads_before_writing(isa, None, &steps, reg)
   }

   fn branches_on(native: Insn) -> bool {
      let branch = Step {
         native: Native::Arm64(native),
         ..plain(Op::Branch(0x2000))
      };
      reads_before_writing(Isa::Aarch64, None, &[branch, plain(CALL)], THIRD)
   }

   #[test]
   fn saving_the_argument_ahead_of_a_call_reads_it() {
      let (base, offset, size) = (31, -16, 8);
      let saved_twice = Op::StorePair {
         values: [THIRD, 30],
         base,
         offset,
         size,
      };
      let saved = Op::Store {
         value: Value::Reg(THIRD),
         base,
         offset: 8,
         size,
      };
      let copied = Op::Move {
         dst: 1,
         src: FOURTH,
      };
      assert!(uses(Isa::Aarch64, &[saved_twice, CALL], THIRD));
      assert!(uses(Isa::Aarch64, &[saved], THIRD));
      assert!(uses(WINDOWS, &[copied, CALL], FOURTH));
   }

   #[test]
   fn any_operand_reads_the_argument() {
      let base = THIRD;
      let (offset, size, scale) = (0, 8, 8);
      let indexed = |base, index| {
         Op::LoadIndexed {
            reg: 0,
            base,
            index,
            scale,
            offset,
            size,
         }
      };
      let pair = Op::LoadPair {
         regs: [0, 1],
         base,
         offset,
         size,
      };
      let compared = Op::CmpMem {
         base,
         offset: 8,
         size,
         value: 0,
      };
      let tested = Op::TestMem {
         base,
         offset,
         size: 1,
         value: 1,
      };
      for op in [
         pair,
         indexed(THIRD, 1),
         indexed(1, THIRD),
         Op::Cmp {
            reg:   THIRD,
            value: 0,
         },
         compared,
         tested,
         Op::Atomic { base, offset },
      ] {
         assert!(uses(Isa::Aarch64, &[op, CALL], THIRD), "{op:?}");
      }
   }

   #[test]
   fn branches_and_unknown_writers_read_the_argument() {
      let (rt, target, nonzero) = (THIRD, 0x2000, false);
      assert!(branches_on(Insn::Cbz {
         rt,
         nonzero,
         target
      }));
      assert!(branches_on(Insn::Tbz {
         rt,
         bit: 0,
         nonzero,
         target
      }));
      let unknown = Step {
         writes: 1 << THIRD,
         ..plain(Op::Other)
      };
      let steps = [unknown, plain(CALL)];
      assert!(reads_before_writing(Isa::Aarch64, None, &steps, THIRD));
   }

   #[test]
   fn a_stack_probe_ends_nothing() {
      let probed = |reg, value, dst, src| [Op::Imm { reg, value }, CALL, Op::Move { dst, src }];
      assert!(uses(WINDOWS, &probed(0, 0x1698, 1, FOURTH), FOURTH));
      assert!(uses(Isa::Aarch64, &probed(15, 0x100, 0, THIRD), THIRD));
   }

   #[test]
   fn other_x86_instructions_name_what_they_read() {
      const LEA_RAX_R9_RDX_8: [u8; 4] = [0x49, 0x8D, 0x04, 0xD1];
      const TEST_R9_R9: [u8; 3] = [0x4D, 0x85, 0xC9];
      const POP_R9: [u8; 2] = [0x41, 0x59];
      let reads = |code: &[u8], reg| x86_bytes_read_reg(code, 0x1000, reg);
      assert!(reads(&LEA_RAX_R9_RDX_8, FOURTH));
      assert!(!reads(&LEA_RAX_R9_RDX_8, 8));
      assert!(reads(&TEST_R9_R9, FOURTH));
      assert!(!reads(&POP_R9, FOURTH));
   }

   #[test]
   fn an_argument_lost_first_stays_unread() {
      let reg = THIRD;
      let zeroed = Op::Imm { reg, value: 0 };
      let addressed = Op::Addr {
         reg,
         target: 0x2000,
      };
      let loaded = Op::Load {
         reg,
         base: 0,
         offset: 0,
         size: 8,
      };
      let copied = Op::Move { dst: 1, src: reg };
      for ops in [&[zeroed, copied][..], &[CALL], &[loaded, CALL], &[
         addressed,
      ]] {
         assert!(!uses(Isa::Aarch64, ops, reg), "{ops:?}");
      }
   }
}
