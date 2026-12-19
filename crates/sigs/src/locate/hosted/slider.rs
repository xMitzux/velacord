use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Index,
      Native,
      Op,
      Reg,
      Value,
      flow::{
         self,
         Val,
      },
   },
   locate::{
      fields,
      hosted::{
         Stored,
         calls_from,
         empty_vec,
         extent,
         inlined,
         is_addr,
         slot_stores,
      },
      selectable::holders,
   },
};

const ANCHORS: [&[u8]; 3] = [b"menu-saturation", b"image-crop-zoom", b"checkpoint-volume"];
const STATE: &[u8] = b"::SliderState";
const REACH: usize = 48;
const ONE: u64 = 0x3F80_0000;
const MARK_ALIGN: u64 = 8;
const MOST: usize = 0x400;

pub const MARK_SIZE: usize = 32;
pub const MARK_LABEL: usize = 0;
pub const MARK_VALUE: usize = 24;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Slider {
   pub new:       usize,
   pub into_any:  usize,
   pub marks:     usize,
   pub percent:   usize,
   pub no_bubble: usize,
   pub size:      usize,
   pub state_new: usize,
   pub state:     StateLayout,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct StateLayout {
   pub tag:   usize,
   pub value: usize,
   pub min:   usize,
   pub max:   usize,
   pub step:  usize,
}

pub fn slider(ix: &Index<'_>) -> Found<Option<Slider>> {
   let mut misses = Vec::new();
   let mut inlines = false;
   let mut news = Vec::new();
   for anchor in ANCHORS {
      match news_at(ix, anchor) {
         Ok(found) if found.is_empty() => inlines = true,
         Ok(found) => news.extend(found),
         Err(err) => misses.push(format!("{}: {err}", String::from_utf8_lossy(anchor))),
      }
   }
   news.sort_unstable();
   news.dedup();
   if news.is_empty() {
      return if inlines {
         Ok(None)
      } else {
         Err(misses.join("; "))
      };
   }
   let (into_any, size) = fields::into_any(ix, "slider::Slider")?;
   let mut built = Vec::new();
   for new in news {
      match built_by(ix, new, size) {
         Ok(found) => built.push(found),
         Err(err) => misses.push(format!("{new:#x}: {err}")),
      }
   }
   let [(new, marks, percent, no_bubble)] = built[..] else {
      return Err(if built.is_empty() {
         misses.join("; ")
      } else {
         format!("Slider::new matched {} times", built.len())
      });
   };
   let (state_new, state) = state_new(ix)?;
   Ok(Some(Slider {
      new,
      into_any,
      marks,
      percent,
      no_bubble,
      size,
      state_new,
      state,
   }))
}

fn built_by(ix: &Index<'_>, new: usize, size: usize) -> Found<(usize, usize, usize, usize)> {
   let built = extent(ix, new, 8)?;
   if built > size {
      return Err(format!(
         "Slider::new fills {built:#x} of a {size:#x}-byte Slider"
      ));
   }
   let marks = empty_vec(ix, new, MARK_ALIGN).or_else(|_| dangling(ix, new))?;
   let (percent, no_bubble) = flags(ix, new)?;
   Ok((new, marks, percent, no_bubble))
}

fn news_at(ix: &Index<'_>, anchor: &[u8]) -> Found<Vec<usize>> {
   let hits = ix.text(anchor);
   if hits.is_empty() {
      return Err(format!(
         "{} matched 0 times",
         String::from_utf8_lossy(anchor)
      ));
   }
   let len = u64::try_from(anchor.len()).map_err(|err| err.to_string())?;
   let mut found = Vec::new();
   let mut inline = false;
   for hit in hits {
      for page in ix.loaders(hit..hit + 1).iter() {
         if inlined(ix, page, hit) {
            inline = true;
            continue;
         }
         let Ok(calls) = calls_from(ix, page, hit) else {
            continue;
         };
         found.extend(
            calls
               .iter()
               .find(|call| is_addr(call.args[0], hit) && call.args[1] == Val::Imm(len))
               .map(|call| call.callee),
         );
      }
   }
   if found.is_empty() && !inline {
      return Err("no page makes a Slider".to_owned());
   }
   Ok(found)
}

fn flags(ix: &Index<'_>, new: usize) -> Found<(usize, usize)> {
   let stored = slot_stores(ix, new)?;
   let percent = stored
      .iter()
      .filter(|store| store.size == 1 && store.value == Some(1))
      .filter_map(|store| usize::try_from(store.offset).ok())
      .collect::<Vec<usize>>();
   let [percent] = percent[..] else {
      return Err(format!("Slider::new sets {} bytes to true", percent.len()));
   };
   let no_bubble = percent
      .checked_sub(7)
      .ok_or_else(|| format!("Slider flag at {percent:#x}"))?;
   let sp = ix.isa.sp();
   let anded = ix
      .func(new)?
      .steps()
      .iter()
      .filter_map(|step| crate::locate::clears(ix, step))
      .filter(|&(base, _, size)| base != sp && size <= 4)
      .filter_map(|(_, offset, size)| Some((usize::try_from(offset).ok()?, usize::from(size))))
      .collect::<Vec<_>>();
   let cleared = (no_bubble..percent).all(|at| {
      let zeroes = stored
         .iter()
         .filter(|store| store.size <= 4 && store.value == Some(0))
         .filter_map(|store| Some((usize::try_from(store.offset).ok()?, store.size)));
      zeroes
         .chain(anded.iter().copied())
         .any(|(start, size)| (start..start + size).contains(&at))
   });
   if !cleared {
      return Err(format!(
         "Slider::new doesn't clear the flags before {percent:#x}"
      ));
   }
   Ok((percent, no_bubble))
}

fn dangling(ix: &Index<'_>, new: usize) -> Found<usize> {
   let stored = slot_stores(ix, new)?;
   let word = |offset: isize, value: u64| {
      stored
         .iter()
         .any(|store| store.offset == offset && store.size == 8 && store.value == Some(value))
   };
   let found = stored
      .iter()
      .filter(|store| store.size == 8 && store.value == Some(MARK_ALIGN))
      .filter(|store| word(store.offset - 8, 0))
      .map(|store| store.offset - 8)
      .collect::<Vec<isize>>();
   let [offset] = found[..] else {
      return Err(format!("Slider::new {new:#x} opens {} Vecs", found.len()));
   };
   usize::try_from(offset).map_err(|_| format!("Slider::new opens a Vec at {offset}"))
}

fn state_new(ix: &Index<'_>) -> Found<(usize, StateLayout)> {
   let (Some(app), Some(value), Some(extra)) =
      (ix.isa.slot_arg(0), ix.isa.slot_arg(1), ix.isa.slot_arg(2))
   else {
      return Err("no cx.new argument registers".to_owned());
   };
   let mut holders = ix
      .text(STATE)
      .into_iter()
      .flat_map(|hit| ix.flat_loaders(hit.saturating_sub(REACH)..hit + 1))
      .map(|func| func.start)
      .collect::<Vec<_>>();
   holders.sort_unstable();
   holders.dedup();
   let mut news = holders
      .iter()
      .filter_map(|&holder| ix.func(holder).ok())
      .flat_map(|holder| holder.calls())
      .collect::<Vec<_>>();
   news.sort_unstable();
   news.dedup();

   let mut found = news
      .into_iter()
      .filter_map(|func| {
         let func = ix.func(func).ok()?;
         if func.size() > MOST {
            return None;
         }
         let steps = func.flat_steps();
         if !fields::bumps(ix, &steps[..steps.len().min(24)], app)
            || !reads_only_value(ix, &steps, value)
            || !untouched(ix, &steps, extra)
         {
            return None;
         }
         let layout = func
            .calls()
            .into_iter()
            .find_map(|callee| layout(ix, callee))?;
         Some((func.size(), func.start, layout))
      })
      .collect::<Vec<_>>();
   found.sort_unstable_by_key(|&(size, start, _)| (size, start));
   let &(_, func, layout) = found.first().ok_or("cx.new(SliderState::new) not found")?;
   if found
      .iter()
      .any(|&(.., other)| other.step != layout.step || other.min != layout.min)
   {
      return Err("the SliderState::new calls disagree on its layout".to_owned());
   }
   Ok((func, layout))
}

fn untouched(ix: &Index<'_>, steps: &[crate::index::Step], reg: Reg) -> bool {
   let held = holders(ix.isa, steps, reg);
   steps.iter().zip(held).all(|(step, mask)| {
      let mut used = floats(ix, step)
         .into_iter()
         .map(|(base, _)| base)
         .collect::<Vec<Reg>>();
      match step.op {
         Op::Load { base, .. } | Op::Offset { base, .. } => used.push(base),
         Op::Store { value, base, .. } => {
            used.push(base);
            if let Value::Reg(value) = value {
               used.push(value);
            }
         },
         Op::Move { src, .. } => used.push(src),
         _ => {},
      }
      used.iter().all(|&base| mask & 1 << base == 0)
   })
}

fn reads_only_value(ix: &Index<'_>, steps: &[crate::index::Step], value: Reg) -> bool {
   let mut held = 1u32 << value;
   let mut reads = 0;
   for step in steps {
      let mut uses = floats(ix, step);
      if let Op::Load { base, offset, .. } | Op::Store { base, offset, .. } = step.op {
         uses.push((base, offset));
      }
      for (base, offset) in uses {
         if held & 1 << base == 0 {
            continue;
         }
         if offset != 0 {
            return false;
         }
         reads += 1;
      }
      if let Op::Move { dst, src } = step.op
         && held & 1 << src != 0
      {
         held |= 1 << dst;
         continue;
      }
      if flow::calls(step) {
         held &= !ix.isa.caller_saved();
      }
      held &= !step.writes;
      if held == 0 {
         break;
      }
   }
   reads == 1
}

fn floats(ix: &Index<'_>, step: &crate::index::Step) -> Vec<(Reg, isize)> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Mnemonic,
      OpKind,
      Register,
   };
   let reg = |bits: u32| Reg::try_from(bits & 31).ok();
   match step.native {
      Native::Arm64(Insn::Other(word)) => {
         let Some(base) = reg(word >> 5) else {
            return Vec::new();
         };
         let imm9 = || isize::try_from((((word >> 12) & 0x1FF) << 23).cast_signed() >> 23).ok();
         let imm7 = || isize::try_from((((word >> 15) & 0x7F) << 25).cast_signed() >> 25).ok();
         match word & 0xFFC0_0000 {
            0xBD40_0000 | 0xBD00_0000 => {
               isize::try_from((word >> 10) & 0xFFF)
                  .map_or_else(|_| Vec::new(), |imm| vec![(base, imm * 4)])
            },
            0x2D40_0000 | 0x2D00_0000 => {
               imm7().map_or_else(Vec::new, |imm| vec![(base, imm * 4), (base, imm * 4 + 4)])
            },
            _ if word & 0xFFE0_0C00 == 0xBC40_0000 || word & 0xFFE0_0C00 == 0xBC00_0000 => {
               imm9().map_or_else(Vec::new, |imm| vec![(base, imm)])
            },
            _ => Vec::new(),
         }
      },
      Native::X86(_) => {
         let Some(code) = ix.image.read(step.at, usize::from(step.len)) else {
            return Vec::new();
         };
         let insn = Decoder::with_ip(64, code, step.at as u64, DecoderOptions::NONE).decode();
         let base = insn.memory_base().full_register();
         let memory = (0..insn.op_count()).any(|at| insn.op_kind(at) == OpKind::Memory);
         if !memory
            || insn.mnemonic() == Mnemonic::Lea
            || insn.memory_size().size() != 4
            || insn.memory_index() != Register::None
            || !base.is_gpr64()
         {
            return Vec::new();
         }
         let offset = isize::try_from(insn.memory_displacement64().cast_signed()).ok();
         u32::try_from(base.number())
            .ok()
            .and_then(reg)
            .zip(offset)
            .map_or_else(Vec::new, |found| vec![found])
      },
      _ => Vec::new(),
   }
}

fn layout(ix: &Index<'_>, func: usize) -> Option<StateLayout> {
   let stored = slot_stores(ix, func).ok()?;
   let slot = ix.isa.slot()?;
   let fields = ix
      .func(func)
      .ok()?
      .steps()
      .iter()
      .flat_map(|step| floats(ix, step))
      .filter(|&(base, _)| base == slot)
      .filter_map(|(_, offset)| usize::try_from(offset).ok())
      .collect::<Vec<usize>>();
   let word = |offset: usize| {
      fields.contains(&offset)
         || stored
            .iter()
            .any(|store: &Stored| usize::try_from(store.offset) == Ok(offset) && store.size == 4)
   };
   let step = stored
      .iter()
      .filter(|store| store.size == 4 && store.value == Some(ONE))
      .map(|store| usize::try_from(store.offset).ok())
      .collect::<Option<Vec<usize>>>()?;
   let [step] = step[..] else {
      return None;
   };
   let (min, max) = (step.checked_sub(8)?, step.checked_sub(4)?);
   if !word(min) || !word(max) {
      return None;
   }
   let tag = stored
      .iter()
      .filter(|store| store.size == 4 && store.value == Some(0))
      .filter_map(|store| usize::try_from(store.offset).ok())
      .filter(|&tag| tag + 12 <= min && word(tag + 4))
      .min()?;
   Some(StateLayout {
      tag,
      value: tag + 4,
      min,
      max,
      step,
   })
}
