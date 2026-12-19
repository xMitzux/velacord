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
   locate::{
      arg_offset,
      copies,
      regs_of,
      seeded_steps,
   },
   only,
};

const OPS: &str = "ops/media_viewer.rs";
const AVATAR: &[u8] = b"avatar";
const AVAT: u64 = 0x7461_7661;
const AR: u64 = 0x7261;
const ITEM_FIELD: &[u8] = b"can_copy_image";
const START_FIELD: &[u8] = b"has_gallery";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct AvatarViewer {
   pub build:        usize,
   pub items:        isize,
   pub hide_options: isize,
   pub copy:         isize,
   pub save:         isize,
}

pub fn avatar_viewer(ix: &Index<'_>) -> Found<AvatarViewer> {
   if ix.text(ITEM_FIELD).is_empty() {
      return unnamed(ix);
   }
   let [copy, save] = fields(ix, ITEM_FIELD, [ITEM_FIELD, b"can_save"])?;
   let [hide_options] = fields(ix, START_FIELD, [b"hide_media_options"])?;
   if save != copy + 1 {
      return Err(format!(
         "ViewerItem keeps can_copy_image at +{copy:#x} and can_save at +{save:#x}"
      ));
   }
   let build = build(ix)?;
   let items = items(ix, &build.flat_steps(), hide_options)?;
   crate::locate::entry_hookable(ix, build.start)?;
   Ok(AvatarViewer {
      build: build.start,
      items,
      hide_options,
      copy,
      save,
   })
}

fn unnamed(ix: &Index<'_>) -> Found<AvatarViewer> {
   if !matches!(ix.isa, crate::index::Isa::X86_64 { .. }) {
      return Err("the viewer's item fields have no names in this build".to_owned());
   }
   let build = build(ix)?;
   let steps = build.flat_steps();
   let item = item_size(ix, &steps)?;
   let hide_options = set_flag(ix, steps.clone())?;
   let items = items(ix, &steps, hide_options)?;
   let (copy, clone) = copy_flag(ix, item)?;
   let save = copy + 1;
   if !reads_save(ix, clone, save) {
      return Err(format!("the save button does not read +{save:#x} of its item"));
   }
   crate::locate::entry_hookable(ix, build.start)?;
   Ok(AvatarViewer {
      build: build.start,
      items,
      hide_options,
      copy,
      save,
   })
}

fn item_size(ix: &Index<'_>, steps: &[Step]) -> Found<isize> {
   const LEAST: usize = 0x100;
   let regs = regs_of(ix, steps);
   let sizes = copies(ix, steps, &regs)
      .into_iter()
      .filter(|copy| copy.len >= LEAST && matches!(copy.src, Val::Stack(_)))
      .map(|copy| copy.len)
      .collect::<Vec<_>>();
   let size = only(sizes, "ViewerItem size")?;
   isize::try_from(size).map_err(|err| err.to_string())
}

fn set_flag(ix: &Index<'_>, steps: Vec<Step>) -> Found<isize> {
   let out = ix.isa.arg(0).ok_or("no return slot")?;
   let steps = seeded_steps(ix, steps, &[(out, 0)]);
   let flags = steps
      .iter()
      .zip(regs_of(ix, &steps))
      .filter_map(|(step, regs)| {
         let Op::Store {
            value,
            base,
            offset,
            size: size @ 1..=2,
         } = step.op
         else {
            return None;
         };
         let at = arg_offset(regs[usize::from(base)])? + offset;
         Some((flow::imm_of(value, &regs)?, at, size))
      })
      .flat_map(|(value, at, size)| {
         value
            .to_le_bytes()
            .into_iter()
            .take(usize::from(size))
            .zip(at..)
            .filter(|&(byte, _)| byte != 0)
      })
      .collect::<Vec<_>>();
   let (value, at) = only(flags, "ViewerStart flag")?;
   if value == 1 { Ok(at) } else { Err(format!("the ViewerStart flag is {value:#x}")) }
}

fn loading<'ix>(ix: &'ix Index<'ix>, text: &[u8]) -> Found<(Func<'ix>, Vec<usize>)> {
   let sites = ix
      .text(text)
      .into_iter()
      .flat_map(|hit| ix.loads_of(hit..hit + 1))
      .map(|(site, _)| site)
      .collect::<Vec<_>>();
   let starts = sites
      .iter()
      .filter_map(|&site| ix.function(site))
      .map(|func| func.start)
      .collect::<Vec<_>>();
   let start = only(starts, &format!("user of {}", String::from_utf8_lossy(text)))?;
   Ok((ix.func(start)?, sites))
}

fn byte_at(step: &Step, regs: &flow::Regs) -> Option<isize> {
   let (base, offset) = match step.op {
      Op::CmpMem {
         base,
         offset,
         size: 1,
         ..
      }
      | Op::TestMem {
         base,
         offset,
         size: 1,
         ..
      }
      | Op::Load {
         base,
         offset,
         size: 1,
         ..
      } => (base, offset),
      _ => return None,
   };
   match regs[usize::from(base)] {
      Val::Stack(at) => Some(at + offset),
      _ => None,
   }
}

fn copy_flag(ix: &Index<'_>, item: isize) -> Found<(isize, usize)> {
   const ARM: usize = 12;
   let second = ix.isa.arg(1).ok_or("no second argument register")?;
   let (func, sites) = loading(ix, b"media-viewer-copy-image")?;
   let steps = func.flat_steps();
   let regs = regs_of(ix, &steps);
   let first = steps
      .iter()
      .position(|step| sites.contains(&step.at))
      .ok_or("the copy button does not decode")?;
   let gate = (0..first)
      .rev()
      .find_map(|at| {
         let flag = byte_at(&steps[at], &regs[at])?;
         let branch = at + 1 + steps[at + 1..].iter().take(2).position(|step| {
            matches!(step.op, Op::Branch(target) if target > steps[first].at)
         })?;
         let call = branch
            + steps[branch..]
               .iter()
               .take(ARM)
               .position(|step| matches!(step.op, Op::Call(_)))?;
         let (Op::Call(clone), Val::Stack(from)) =
            (steps[call].op, regs[call][usize::from(second)])
         else {
            return None;
         };
         (0..item).contains(&(flag - from)).then_some((flag - from, clone))
      });
   gate.ok_or_else(|| "the copy button checks no flag of its item".to_owned())
}

fn reads_save(ix: &Index<'_>, clone: usize, save: isize) -> bool {
   let Some(second) = ix.isa.arg(1) else {
      return false;
   };
   let Ok((func, _)) = loading(ix, b"media-viewer-save") else {
      return false;
   };
   let steps = func.flat_steps();
   let regs = regs_of(ix, &steps);
   let cloned = steps
      .iter()
      .zip(&regs)
      .filter(|(step, _)| step.op == Op::Call(clone))
      .filter_map(|(_, regs)| match regs[usize::from(second)] {
         Val::Stack(at) => Some(at + save),
         _ => None,
      })
      .collect::<Vec<_>>();
   steps
      .iter()
      .zip(&regs)
      .any(|(step, regs)| byte_at(step, regs).is_some_and(|at| cloned.contains(&at)))
}

fn build<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   let ops = ix.source(OPS);
   let mut found = Vec::<Func<'ix>>::new();
   for op in ops.iter() {
      for callee in op.calls() {
         if found.iter().any(|func| func.start == callee) {
            continue;
         }
         if let Some(func) = ix.function(callee)
            && names_avatar(ix, &func.steps())
         {
            found.push(func);
         }
      }
   }
   let build = match found[..] {
      [one] => one,
      [] => return Err(format!("nothing {OPS} calls names an item \"avatar\"")),
      _ => {
         return Err(format!(
            "{} functions {OPS} calls name an item \"avatar\"",
            found.len()
         ));
      },
   };
   let callers = build.callers();
   if callers.len() != 1
      || !callers
         .iter()
         .all(|caller| ops.iter().any(|op| op.start == caller.start))
   {
      return Err(format!(
         "{build:?} has {} callers, not just the avatar_viewer op",
         callers.len()
      ));
   }
   Ok(build)
}

fn names_avatar(ix: &Index<'_>, steps: &[Step]) -> bool {
   let copied = steps.iter().any(|step| {
      matches!(step.op, Op::Addr { target, .. }
         if ix.image.read(target, AVATAR.len()) == Some(AVATAR))
   });
   copied
      || steps.windows(2).any(|pair| {
         [[0, 1], [1, 0]].into_iter().any(|[head, tail]| {
            matches!(
               (pair[head].op, pair[tail].op),
               (
                  Op::Store { value: Value::Imm(AVAT), base, offset, size: 4 },
                  Op::Store { value: Value::Imm(AR), base: next, offset: after, size: 2 },
               ) if next == base && after == offset + 4
            )
         })
      })
}

fn items(ix: &Index<'_>, steps: &[Step], hide_options: isize) -> Found<isize> {
   let covers =
      |offset: isize, size: u8| (offset..offset + isize::from(size)).contains(&hide_options);
   let mut starts = steps.iter().enumerate().filter_map(|(at, step)| {
      let Op::Store {
         value,
         base,
         offset,
         size,
      } = step.op
      else {
         return None;
      };
      let immediate = match value {
         Value::Imm(_) => true,
         Value::Reg(reg) => {
            steps[..at]
               .iter()
               .rfind(|step| step.writes & 1 << reg != 0)
               .is_some_and(|step| matches!(step.op, Op::Imm { .. }))
         },
      };
      (immediate && size <= 2 && covers(offset, size)).then_some((at, base))
   });
   let (flags, start) = match (starts.next(), starts.next()) {
      (Some(start), None) => start,
      (None, _) => return Err("nothing writes the ViewerStart's flags".to_owned()),
      (Some(_), Some(_)) => return Err("the ViewerStart's flags are written twice".to_owned()),
   };
   let ret = ix.isa.ret();
   let mut stored = Vec::new();
   for (at, step) in steps.iter().enumerate() {
      let (base, slots) = match step.op {
         Op::Store {
            value: Value::Reg(value),
            base,
            offset,
            size: 8,
         } => (base, [Some((value, offset)), None]),
         Op::StorePair {
            values: [first, second],
            base,
            offset,
            size: 8,
         } => (base, [Some((first, offset)), Some((second, offset + 8))]),
         _ => continue,
      };
      let (first, last) = (at.min(flags), at.max(flags));
      let kept = steps[first + 1..last]
         .iter()
         .all(|step| step.writes & 1 << start == 0);
      if base != start || !kept {
         continue;
      }
      for (value, offset) in slots.into_iter().flatten() {
         if returned(&steps[..at], value, ret) {
            stored.push(offset);
         }
      }
   }
   match stored[..] {
      [items] => Ok(items),
      _ => {
         Err(format!(
            "the ViewerStart gets {} allocations stored, not one",
            stored.len()
         ))
      },
   }
}

fn returned(before: &[Step], mut reg: Reg, ret: Reg) -> bool {
   for step in before.iter().rev() {
      if matches!(step.op, Op::Call(_)) && reg == ret {
         return true;
      }
      if step.writes & 1 << reg == 0 {
         continue;
      }
      let Op::Move { dst, src } = step.op else {
         return false;
      };
      if dst != reg {
         return false;
      }
      reg = src;
   }
   false
}

fn fields<const N: usize>(ix: &Index<'_>, anchor: &[u8], names: [&[u8]; N]) -> Found<[isize; N]> {
   let what = String::from_utf8_lossy(anchor);
   let mut sites = Vec::new();
   for hit in ix.text(anchor) {
      sites.extend(ix.loads_of(hit..hit + 1).into_iter().map(|(site, _)| site));
   }
   let mut funcs = sites.iter().filter_map(|&site| ix.function(site));
   let serialize = match (funcs.next(), funcs.next()) {
      (Some(func), None) => func,
      (None, _) => return Err(format!("nothing loads {what}")),
      (Some(_), Some(_)) => return Err(format!("{} sites load {what}", sites.len())),
   };
   let (Some(name_reg), Some(field_reg)) = (ix.isa.arg(1), ix.isa.arg(3)) else {
      return Err("no argument registers".to_owned());
   };
   let steps = serialize.steps();
   let mut offsets = [0; N];
   for (slot, name) in offsets.iter_mut().zip(names) {
      let shown = String::from_utf8_lossy(name);
      let loaded = steps.iter().position(|step| {
         matches!(step.op, Op::Addr { reg, target } if reg == name_reg
            && ix.image.read(target, name.len()) == Some(name))
      });
      let Some(loaded) = loaded else {
         return Err(format!("{serialize:?} doesn't name {shown}"));
      };
      let is_call = |step: &Step| matches!(step.op, Op::Call(_));
      let from = steps[..loaded]
         .iter()
         .rposition(is_call)
         .map_or(0, |call| call + 1);
      let to = steps[loaded..]
         .iter()
         .position(is_call)
         .map_or(steps.len(), |call| loaded + call);
      let mut found = (from..to).filter_map(|at| {
         match steps[at].op {
            Op::Offset { reg, offset, .. } if reg == field_reg => Some((at, offset)),
            _ => None,
         }
      });
      let (Some((set, offset)), None) = (found.next(), found.next()) else {
         return Err(format!(
            "{serialize:?} passes no single address with {shown}"
         ));
      };
      if steps[set + 1..to]
         .iter()
         .any(|step| step.writes & 1 << field_reg != 0)
      {
         return Err(format!(
            "{serialize:?} changes the address it passes with {shown}"
         ));
      }
      *slot = offset;
   }
   Ok(offsets)
}

pub fn image_view(ix: &Index<'_>) -> Found<usize> {
   let mut found = ix.literal(b"media-viewer-image-menu").iter().map(|func| func.start).collect::<Vec<_>>();
   found.sort_unstable();
   found.dedup();
   match found[..] {
      [one] => {
         crate::locate::entry_hookable(ix, one)?;
         Ok(one)
      },
      [] => Err("nothing names \"media-viewer-image-menu\"".to_owned()),
      _ => Err(format!("{} functions name \"media-viewer-image-menu\"", found.len())),
   }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ImageViewer {
   pub view:   usize,
   pub index:  usize,
   pub zoom:   usize,
   pub items:  usize,
   pub count:  usize,
   pub stride: usize,
}

const ITEMS: usize = 67 * 8;
const COUNT: usize = 68 * 8;
const ITEM_BYTES: usize = 760;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
   Viewer(i64),
   Field(i64),
   Returned(usize, Option<i64>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Lookup {
   index:  i64,
   items:  i64,
   count:  i64,
   stride: u64,
}

fn x86_lookup(
   ix: &Index<'_>,
   start: usize,
   entry: iced_x86::Register,
   at: i64,
   depth: usize,
) -> Vec<Lookup> {
   use std::collections::HashMap;

   use iced_x86::{
      Decoder,
      DecoderOptions,
      Mnemonic,
      OpKind,
      Register,
   };
   const LOOKAHEAD: usize = 8;
   const SMALL: usize = 0x100;
   let crate::index::Isa::X86_64 { win64 } = ix.isa else {
      return Vec::new();
   };
   let Ok(func) = ix.func(start) else {
      return Vec::new();
   };
   let Some(code) = ix.image.read(func.start, func.size()) else {
      return Vec::new();
   };
   let first = if win64 { Register::RCX } else { Register::RDI };
   let volatile: &[Register] = if win64 {
      &[
         Register::RAX,
         Register::RCX,
         Register::RDX,
         Register::R8,
         Register::R9,
         Register::R10,
         Register::R11,
      ]
   } else {
      &[
         Register::RAX,
         Register::RCX,
         Register::RDX,
         Register::RSI,
         Register::RDI,
         Register::R8,
         Register::R9,
         Register::R10,
         Register::R11,
      ]
   };
   let insns = Decoder::with_ip(64, code, func.start as u64, DecoderOptions::NONE)
      .into_iter()
      .collect::<Vec<_>>();
   let mut held = HashMap::<Register, Held>::from([(entry, Held::Viewer(at))]);
   let mut found = Vec::new();
   let mut getters = Vec::new();
   let memory = |held: &HashMap<Register, Held>, insn: &iced_x86::Instruction| {
      if insn.memory_index() != Register::None || insn.memory_size().size() != 8 {
         return None;
      }
      match held.get(&insn.memory_base().full_register()) {
         Some(Held::Viewer(base)) => Some(base + insn.memory_displacement64().cast_signed()),
         _ => None,
      }
   };
   let getter = |source: Held| {
      match source {
         Held::Field(field) => Some(field),
         Held::Returned(target, Some(base)) => {
            let code = ix.image.read(target, 24)?;
            let body = Decoder::with_ip(64, code, target as u64, DecoderOptions::NONE)
               .into_iter()
               .take(5)
               .filter(|insn| {
                  !matches!(insn.mnemonic(), Mnemonic::Push | Mnemonic::Pop)
                     && !(insn.mnemonic() == Mnemonic::Mov
                        && insn.op0_register() == Register::RBP
                        && insn.op1_register() == Register::RSP)
               })
               .collect::<Vec<_>>();
            let [load, ret, ..] = body[..] else {
               return None;
            };
            (load.mnemonic() == Mnemonic::Mov
               && load.op0_register() == Register::RAX
               && load.op1_kind() == OpKind::Memory
               && load.memory_base() == first
               && load.memory_index() == Register::None
               && ret.mnemonic() == Mnemonic::Ret)
               .then(|| base + load.memory_displacement64().cast_signed())
         },
         Held::Viewer(_) | Held::Returned(_, None) => None,
      }
   };
   for (position, insn) in insns.iter().enumerate() {
      let to = (insn.op_count() > 0 && insn.op0_kind() == OpKind::Register)
         .then(|| insn.op0_register().full_register());
      match insn.mnemonic() {
         Mnemonic::Call => {
            let arg = held.get(&first).copied();
            let target = if insn.is_ip_rel_memory_operand() {
               usize::try_from(insn.ip_rel_memory_address())
                  .ok()
                  .and_then(|slot| ix.image.read_usize(slot))
                  .unwrap_or(0)
            } else {
               usize::try_from(insn.near_branch_target()).unwrap_or(0)
            };
            let base = match arg {
               Some(Held::Viewer(base)) => Some(base),
               _ => None,
            };
            if let Some(base) = base {
               getters.push((target, base));
            }
            for register in volatile {
               held.remove(register);
            }
            if target != 0 {
               held.insert(Register::RAX, Held::Returned(target, base));
            }
            continue;
         },
         Mnemonic::Cmp if insn.op_kind(0) == OpKind::Register => {
            let left = held.get(&insn.op0_register().full_register()).copied();
            let right = match insn.op1_kind() {
               OpKind::Register => held.get(&insn.op1_register().full_register()).copied(),
               OpKind::Memory => memory(&held, insn).map(Held::Field),
               _ => None,
            };
            for (index, count) in [(left, right), (right, left)] {
               let (Some(index), Some(Held::Field(count))) = (index, count) else {
                  continue;
               };
               let Some(index) = getter(index) else {
                  continue;
               };
               let window = &insns[position + 1..insns.len().min(position + 1 + LOOKAHEAD)];
               let stride = window.iter().find_map(|next| {
                  (next.mnemonic() == Mnemonic::Imul && next.op_count() == 3)
                     .then(|| next.immediate(2))
                     .map(|stride| (stride, next.op0_register().full_register()))
               });
               let Some((stride, scaled)) = stride else {
                  continue;
               };
               let items = window.iter().find_map(|next| {
                  (next.mnemonic() == Mnemonic::Add
                     && next.op_kind(0) == OpKind::Register
                     && next.op0_register().full_register() == scaled
                     && next.op_kind(1) == OpKind::Memory)
                     .then(|| memory(&held, next))
                     .flatten()
               });
               if let Some(items) = items.filter(|&items| items + 8 == count) {
                  found.push(Lookup {
                     index,
                     items,
                     count,
                     stride,
                  });
               }
            }
            continue;
         },
         _ => {},
      }
      let Some(to) = to else {
         continue;
      };
      let value = match insn.mnemonic() {
         Mnemonic::Mov if insn.op1_kind() == OpKind::Register => {
            held.get(&insn.op1_register().full_register()).copied()
         },
         Mnemonic::Mov if insn.op1_kind() == OpKind::Memory => memory(&held, insn).map(Held::Field),
         Mnemonic::Lea => {
            match held.get(&insn.memory_base().full_register()) {
               Some(Held::Viewer(base)) if insn.memory_index() == Register::None => {
                  Some(Held::Viewer(
                     base + insn.memory_displacement64().cast_signed(),
                  ))
               },
               _ => None,
            }
         },
         Mnemonic::Add
            if insn.op1_kind() != OpKind::Register && insn.op1_kind() != OpKind::Memory =>
         {
            match held.get(&to) {
               Some(Held::Viewer(base)) => {
                  Some(Held::Viewer(base + insn.immediate(1).cast_signed()))
               },
               _ => None,
            }
         },
         Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push => continue,
         _ => None,
      };
      match value {
         Some(value) => held.insert(to, value),
         None => held.remove(&to),
      };
   }
   if found.is_empty() && depth > 0 {
      getters.sort_unstable();
      getters.dedup();
      for (target, base) in getters {
         if ix.func(target).is_ok_and(|callee| callee.size() <= SMALL) {
            found.extend(x86_lookup(ix, target, first, base, depth - 1));
         }
      }
   }
   found
}

pub fn image_viewer(ix: &Index<'_>) -> Found<ImageViewer> {
   const INDEX_BEFORE_ZOOM: isize = 0x40;
   let view = image_view(ix)?;
   let place = usize::from(matches!(ix.isa, crate::index::Isa::X86_64 { .. }));
   let viewer = ix.isa.arg(place).ok_or("no viewer argument register")?;
   let steps = seeded_steps(ix, ix.func(view)?.flat_steps(), &[(viewer, 0)]);
   let regs = regs_of(ix, &steps);
   let mut zooms = Vec::new();
   let mut words = Vec::new();
   for (step, regs) in steps.iter().zip(&regs) {
      match step.op {
         Op::VecLoad { base, offset, size: 4, .. } => {
            zooms.extend(arg_offset(regs[usize::from(base)]).map(|at| at + offset));
         },
         Op::Load { base, offset, size: 8, .. } => {
            words.extend(arg_offset(regs[usize::from(base)]).map(|at| at + offset));
         },
         _ => {
            if let Some((base, offset)) = movss_from(ix, step) {
               zooms.extend(arg_offset(regs[usize::from(base)]).map(|at| at + offset));
            }
         },
      }
   }
   let zoom = only(zooms, "image viewer zoom")?;
   let field = |at: i64| usize::try_from(at).map_err(|err| err.to_string());
   let entry = match ix.isa {
      crate::index::Isa::X86_64 { win64: true } => Some(iced_x86::Register::RDX),
      crate::index::Isa::X86_64 { win64: false } => Some(iced_x86::Register::RSI),
      _ => None,
   };
   if let Some(entry) = entry {
      let mut lookups = x86_lookup(ix, view, entry, 0, 1);
      lookups.sort_unstable_by_key(|found| (found.index, found.items, found.count, found.stride));
      lookups.dedup();
      let [lookup] = lookups[..] else {
         return Err(format!(
            "the image viewer looks up its item {} times",
            lookups.len()
         ));
      };
      if lookup.items + 8 != lookup.count || lookup.stride == 0 {
         return Err(format!("the image viewer items look odd: {lookup:x?}"));
      }
      return Ok(ImageViewer {
         view,
         index: field(lookup.index)?,
         zoom: usize::try_from(zoom).map_err(|err| err.to_string())?,
         items: field(lookup.items)?,
         count: field(lookup.count)?,
         stride: usize::try_from(lookup.stride).map_err(|err| err.to_string())?,
      });
   }
   let index = zoom - INDEX_BEFORE_ZOOM;
   if !words.contains(&index) {
      return Err(format!("the image viewer zooms at +{zoom:#x} but reads no item index at +{index:#x}"));
   }
   Ok(ImageViewer {
      view,
      index: usize::try_from(index).map_err(|err| err.to_string())?,
      zoom: usize::try_from(zoom).map_err(|err| err.to_string())?,
      items: ITEMS,
      count: COUNT,
      stride: ITEM_BYTES,
   })
}

fn movss_from(ix: &Index<'_>, step: &Step) -> Option<(Reg, isize)> {
   use iced_x86::{
      Code,
      Decoder,
      DecoderOptions,
      Mnemonic,
      OpKind,
      Register,
   };
   if !matches!(step.native, Native::X86(Mnemonic::Movss)) {
      return None;
   }
   let code = ix.image.read(step.at, usize::from(step.len))?;
   let insn = Decoder::new(64, code, DecoderOptions::NONE).decode();
   let base = insn.memory_base();
   let plain = insn.code() == Code::Movss_xmm_xmmm32
      && insn.op1_kind() == OpKind::Memory
      && insn.memory_index() == Register::None
      && base.is_gpr64();
   if !plain {
      return None;
   }
   let base = Reg::try_from(base.number()).ok()?;
   Some((base, insn.memory_displacement64().cast_signed() as isize))
}
