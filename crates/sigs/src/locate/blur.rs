use std::collections::HashMap;

use iced_x86::{
   Decoder,
   DecoderOptions,
   Instruction,
   Mnemonic,
   OpKind,
   Register,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Isa,
      flow,
   },
   layout,
};

const TYPE_NAME: &[u8] = b"mana_gpui::components::render_effects::Effected";
const REQUEST_LAYOUT_SLOT: usize = 0x20;
const ONE: u64 = 0x3F80_0000;
const ONES: u64 = 0x3F80_0000_3F80_0000;
const CONSTRUCTOR_MOST: usize = 0x400;
const GETTER_MOST: usize = 0x20;
const TLS_SLOTS: u64 = 0x58;
pub const PRESETS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EffectedLayout {
   pub size:     usize,
   pub scope:    usize,
   pub mask:     usize,
   pub child:    usize,
   pub opacity:  usize,
   pub blur:     usize,
   pub tint:     usize,
   pub backdrop: usize,
   pub bleed:    usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Scope {
   Getter(usize),
   Thread(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Preset {
   pub at:    usize,
   pub size:  usize,
   pub value: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Blur {
   pub into_any:    usize,
   pub constructor: usize,
   pub scope:       Scope,
   pub layout:      EffectedLayout,
   pub presets:     [Option<Preset>; PRESETS],
}

pub fn blur(ix: &CodeMap<'_>) -> Found<Blur> {
   let Isa::X86_64 { win64 } = ix.isa else {
      return Err("render effects are only read on x86-64".to_owned());
   };
   let arg0 = if win64 { Register::RCX } else { Register::RDI };
   let name = crate::one("Effected type name", &ix.text(TYPE_NAME))?;
   let users = ix.loaders(name..name + 1);
   if users.is_empty() {
      return Err("Effected type name user fits 0 times".to_owned());
   }
   let mut tables = Vec::new();
   let mut missed = None;
   for user in users.iter() {
      match user
         .callers()
         .one("Drawable<Effected>::request_layout")
         .and_then(|shape_of_request| vtable(ix, shape_of_request.start, name))
      {
         Ok(table) => tables.push(table),
         Err(err) => missed = Some(err),
      }
   }
   crate::distinct(&mut tables);
   let vtable = match tables[..] {
      [table] => table,
      [] => {
         return Err(missed.unwrap_or_else(|| "Drawable<Effected> vtable fits 0 times".to_owned()));
      },
      _ => {
         return Err(format!(
            "Drawable<Effected> vtable fits {} times",
            tables.len()
         ));
      },
   };
   let into_any = into_any(ix, vtable)?;
   let size = moved_size(ix, into_any)?;

   let mut starts = ix
      .call_sites(into_any)
      .into_iter()
      .filter_map(|site| ix.function(site))
      .filter(|func| func.start != into_any && func.size() <= CONSTRUCTOR_MOST)
      .map(|func| func.start)
      .collect::<Vec<usize>>();
   crate::distinct(&mut starts);
   let mut shapes = Vec::new();
   let mut last_err = None;
   for start in starts {
      let Some(func) = ix.function(start) else {
         continue;
      };
      let Some(code) = ix.image.read(func.start, func.size()) else {
         continue;
      };
      match constructor(
         code,
         func.start,
         arg0,
         |target| is_scope_getter(ix, target),
         |addr| {
            ix.image
               .read(addr, 8)
               .and_then(|bytes| bytes.try_into().ok())
               .map(u64::from_le_bytes)
         },
      ) {
         Ok(shape) => shapes.push((start, shape)),
         Err(err) => last_err = Some(err),
      }
   }
   let Some((constructor, (shape, scope, presets))) = shapes.first() else {
      return Err(format!(
         "no Effected constructor calls {into_any:#x} ({})",
         last_err.unwrap_or_else(|| "no small callers".to_owned())
      ));
   };
   if shapes
      .iter()
      .any(|(_, other)| (other.0, other.1) != (*shape, *scope) || !same_presets(&other.2, presets))
   {
      return Err(format!("Effected constructors disagree: {shapes:x?}"));
   }
   let (constructor, shape, scope) = (*constructor, *shape, *scope);
   let layout = validate(EffectedLayout { size, ..shape })?;
   let presets = presets_of(&layout, presets)?;
   Ok(Blur {
      into_any,
      constructor,
      scope,
      layout,
      presets,
   })
}

fn vtable(ix: &CodeMap<'_>, shape_of_request: usize, name: usize) -> Found<usize> {
   if !ix
      .image
      .segments
      .iter()
      .any(|segment| segment.contains(name))
   {
      return Err("Effected type name is outside every segment".to_owned());
   }
   let reaches = |entry: usize| {
      entry == shape_of_request
         || ix.image.read(entry, 5).is_some_and(|bytes| {
            bytes[0] == 0xE9
               && i32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]])
                  .try_into()
                  .ok()
                  .and_then(|rel: isize| (entry + 5).checked_add_signed(rel))
                  == Some(shape_of_request)
         })
         || ix.image.read(entry, 6).is_some_and(|bytes| {
            bytes[..2] == [0xFF, 0x25]
               && i32::from_le_bytes([bytes[2], bytes[3], bytes[4], bytes[5]])
                  .try_into()
                  .ok()
                  .and_then(|rel: isize| (entry + 6).checked_add_signed(rel))
                  .and_then(|slot| ix.image.one_word_from(slot))
                  == Some(shape_of_request)
         })
   };
   let mut previous = None;
   let mut found = Vec::new();
   let tables = ix
      .image
      .segments
      .iter()
      .filter(|segment| !ix.image.is_made_of_code(segment.addr))
      .flat_map(|segment| ix.each_load(segment.addr..segment.addr + segment.bytes.len()));
   for (_, table) in tables {
      if previous.replace(table) == Some(table) || table % 8 != 0 {
         continue;
      }
      let entry = ix.image.one_word_from(table + REQUEST_LAYOUT_SLOT);
      if !entry.is_some_and(reaches) {
         continue;
      }
      let drop = ix.image.one_word_from(table);
      let size = ix.image.one_word_from(table + 8);
      let align = ix.image.one_word_from(table + 0x10);
      if drop.is_some_and(|drop| ix.image.is_made_of_code(drop))
         && size.is_some_and(|size| (0x40..=0x400).contains(&size))
         && align.is_some_and(|align| align.is_power_of_two() && align <= 16)
      {
         found.push(table);
      }
   }
   crate::distinct(&mut found);
   crate::one("Drawable<Effected> vtable", &found)
}

fn into_any(ix: &CodeMap<'_>, vtable: usize) -> Found<usize> {
   let loaders = ix.loaders(vtable..vtable + 1);
   let starts = loaders
      .iter()
      .map(|func| func.start)
      .collect::<Vec<usize>>();
   let roots = loaders
      .iter()
      .filter(|func| {
         !loaders
            .iter()
            .any(|other| other.start != func.start && other.calls().contains(&func.start))
      })
      .map(|func| func.start)
      .collect::<Vec<usize>>();
   crate::only(
      roots,
      &format!("Effected::into_any_element among {starts:x?}"),
   )
}

fn moved_size(ix: &CodeMap<'_>, into_any: usize) -> Found<usize> {
   let third = ix.isa.takes(2)?;
   let steps = ix.func(into_any)?.steps();
   let before_call = |next: usize| steps[next..].iter().take(3).any(flow::calls);
   let mut sizes = steps.iter().zip(1..).filter_map(|(step, next)| {
      let (reg, size) = step.op.constant()?;
      (reg == third && before_call(next)).then_some(size)
   });
   let size = sizes.next().and_then(|size| usize::try_from(size).ok());
   size.ok_or_else(|| format!("Effected::into_any_element {into_any:#x} copies no sized value"))
}

fn is_scope_getter(ix: &CodeMap<'_>, target: usize) -> bool {
   let Some(code) = ix.image.read(target, 16) else {
      return false;
   };
   let first = Decoder::with_ip(64, code, target as u64, DecoderOptions::NONE).decode();
   match usize::try_from(first.near_branch_target()) {
      Ok(tail) if first.mnemonic() == Mnemonic::Jmp && tail != 0 && tail != target => {
         is_tls_read(ix, tail)
      },
      _ => is_tls_read(ix, target),
   }
}

fn is_tls_read(ix: &CodeMap<'_>, target: usize) -> bool {
   let Some(code) = ix.image.read(target, GETTER_MOST) else {
      return false;
   };
   let mut decoder = Decoder::with_ip(64, code, target as u64, DecoderOptions::NONE);
   let mut tls = false;
   for insn in decoder.iter().take(6) {
      if insn.is_invalid() || matches!(insn.mnemonic(), Mnemonic::Call | Mnemonic::Jmp) {
         return false;
      }
      if insn.mnemonic() == Mnemonic::Ret {
         return tls;
      }
      tls |= insn.segment_prefix() == Register::GS && insn.memory_displacement64() == TLS_SLOTS;
   }
   false
}

fn immediate(insn: &Instruction) -> Option<u64> {
   insn.try_immediate(1).ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
   Scope,
   Child,
   Mask,
   Pair(u64),
}

type Slot = (Register, i64);

fn frame_slot(insn: &Instruction) -> Option<Slot> {
   (insn.memory_index() == Register::None
      && matches!(insn.memory_base(), Register::RBP | Register::RSP))
   .then(|| {
      (
         insn.memory_base(),
         insn.memory_displacement64().cast_signed(),
      )
   })
}

pub fn constructor(
   code: &[u8],
   ip: usize,
   arg0: Register,
   scope_getter: impl Fn(usize) -> bool,
   read_u64: impl Fn(usize) -> Option<u64>,
) -> Found<(EffectedLayout, Scope, Vec<Preset>)> {
   let mut decoder = Decoder::with_ip(64, code, ip as u64, DecoderOptions::NONE);
   let mut out = None::<Register>;
   let mut calls = 0;
   let mut sret = None::<Slot>;
   let mut child_tmp = None::<Slot>;
   let mut getter = None::<Scope>;
   let mut thread = None::<(Register, i64)>;
   let mut just_got = false;
   let mut held = HashMap::<Register, Held>::new();
   let mut minus_one = Vec::<Slot>::new();
   let mut constants = HashMap::<Slot, (usize, u64)>::new();
   let mut copied = HashMap::<Register, Slot>::new();
   let mut presets = Vec::<Preset>::new();
   let (mut scope, mut mask, mut child, mut opacity, mut tint, mut bleed) =
      (None, None, None, None, None, None);
   let mut floats = Vec::<usize>::new();
   for insn in decoder.iter() {
      if insn.is_invalid() || insn.mnemonic() == Mnemonic::Ret {
         break;
      }
      let mnemonic = insn.mnemonic();
      if mnemonic == Mnemonic::Call {
         let target = usize::try_from(insn.near_branch_target()).unwrap_or(0);
         if scope_getter(target) {
            getter = Some(Scope::Getter(target));
            just_got = true;
         } else {
            just_got = false;
            if getter.is_none()
               && let Some(slot) = sret
            {
               child_tmp = Some(slot);
            }
         }
         sret = None;
         calls += 1;
         held.clear();
         copied.clear();
         thread = None;
         continue;
      }
      if let Some((base, at)) = thread
         && getter.is_none()
         && insn.op0_kind() == OpKind::Register
         && insn.op0_register().is_xmm()
         && insn.memory_size().size() == 16
         && insn.memory_base() == base
         && insn.memory_index() == Register::None
      {
         getter = Some(Scope::Thread(
            at + insn.memory_displacement64().cast_signed(),
         ));
         held.insert(insn.op0_register(), Held::Scope);
         copied.remove(&insn.op0_register());
         continue;
      }
      if insn.op0_kind() == OpKind::Register && insn.op0_register().is_gpr() {
         let to = insn.op0_register();
         thread = match (mnemonic, thread) {
            (Mnemonic::Mov, _)
               if insn.op1_kind() == OpKind::Memory
                  && insn.segment_prefix() == Register::FS
                  && insn.memory_base() == Register::None
                  && insn.memory_index() == Register::None
                  && insn.memory_displacement64() == 0 =>
            {
               Some((to, 0))
            },
            (Mnemonic::Lea, Some((base, at)))
               if insn.memory_base() == base && insn.memory_index() == Register::None =>
            {
               Some((to, at + insn.memory_displacement64().cast_signed()))
            },
            (Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push, kept) => kept,
            (_, Some((base, _))) if base.full_register() == to.full_register() => None,
            (_, kept) => kept,
         };
      }
      let to_out = insn.op0_kind() == OpKind::Memory
         && insn.memory_index() == Register::None
         && Some(insn.memory_base()) == out;
      let at = usize::try_from(insn.memory_displacement64()).ok();
      match mnemonic {
         Mnemonic::Mov
            if calls == 0
               && out.is_none()
               && insn.op0_kind() == OpKind::Register
               && insn.op1_kind() == OpKind::Register
               && insn.op1_register() == arg0 =>
         {
            out = Some(insn.op0_register());
         },
         Mnemonic::Lea if insn.op0_register() == arg0 => sret = frame_slot(&insn),
         Mnemonic::Mov if insn.op0_kind() == OpKind::Memory && !to_out => {
            if insn.memory_size().size() == 8
               && immediate(&insn) == Some(u64::MAX)
               && let Some(slot) = frame_slot(&insn)
            {
               minus_one.push(slot);
            }
            if let Some(slot) = frame_slot(&insn) {
               match immediate(&insn) {
                  Some(value) => constants.insert(slot, (insn.memory_size().size(), value)),
                  None => constants.remove(&slot),
               };
            }
         },
         Mnemonic::Mov if to_out && insn.op1_kind() == OpKind::Register => {
            if let (Some(at), Some(&slot)) = (at, copied.get(&copy_key(insn.op1_register()))) {
               presets.extend(copied_constants(&constants, slot, at, 8));
            }
         },
         Mnemonic::Mov if to_out => {
            match (insn.memory_size().size(), immediate(&insn)) {
               (4, Some(ONE)) => opacity = at,
               (8, Some(u64::MAX)) => mask = at,
               (1, Some(0)) => bleed = at,
               _ => {},
            }
         },
         Mnemonic::Movups | Mnemonic::Movaps | Mnemonic::Movdqu | Mnemonic::Movdqa if to_out => {
            if let (Some(at), Some(&slot)) = (at, copied.get(&insn.op1_register())) {
               presets.extend(copied_constants(&constants, slot, at, 16));
            }
            match held.get(&insn.op1_register()) {
               Some(Held::Scope) => scope = at,
               Some(Held::Child) => child = child.or(at),
               Some(Held::Mask) => mask = at,
               _ => {},
            }
         },
         Mnemonic::Movups | Mnemonic::Movaps | Mnemonic::Movdqu | Mnemonic::Movdqa
            if insn.op0_kind() == OpKind::Register && insn.op1_kind() == OpKind::Memory =>
         {
            let slot = frame_slot(&insn);
            match slot {
               Some(slot) => copied.insert(insn.op0_register(), slot),
               None => copied.remove(&insn.op0_register()),
            };
            let value = if just_got
               && insn.memory_base() == Register::RAX
               && insn.memory_displacement64() == 0
            {
               Some(Held::Scope)
            } else if slot.is_some() && slot == child_tmp {
               Some(Held::Child)
            } else if slot.is_some_and(|slot| minus_one.contains(&slot)) {
               Some(Held::Mask)
            } else {
               None
            };
            match value {
               Some(value) => held.insert(insn.op0_register(), value),
               None => held.remove(&insn.op0_register()),
            };
         },
         Mnemonic::Movss if to_out => floats.extend(at),
         Mnemonic::Movsd if to_out => {
            if let Some(&Held::Pair(value)) = held.get(&insn.op1_register()) {
               tint = at.map(|at| (at, value));
            }
         },
         Mnemonic::Movsd
            if insn.op0_kind() == OpKind::Register && insn.is_ip_rel_memory_operand() =>
         {
            match usize::try_from(insn.ip_rel_memory_address())
               .ok()
               .and_then(&read_u64)
            {
               Some(value) => held.insert(insn.op0_register(), Held::Pair(value)),
               None => held.remove(&insn.op0_register()),
            };
         },
         _ => {
            if insn.op0_kind() == OpKind::Register {
               held.remove(&insn.op0_register());
            }
         },
      }
      if insn.op0_kind() == OpKind::Register {
         let to = copy_key(insn.op0_register());
         let from_frame = matches!(
            mnemonic,
            Mnemonic::Mov
               | Mnemonic::Movups
               | Mnemonic::Movaps
               | Mnemonic::Movdqu
               | Mnemonic::Movdqa
         ) && insn.op1_kind() == OpKind::Memory;
         match frame_slot(&insn).filter(|_| from_frame) {
            Some(slot) if to.is_gpr64() || to.is_xmm() => copied.insert(to, slot),
            _ => copied.remove(&to),
         };
      }
   }

   let getter = getter.ok_or("Effected constructor reads no scope")?;
   let opacity = opacity.ok_or("Effected opacity 1.0 not stored")?;
   let blur = opacity + 4;
   if !floats.contains(&blur) {
      return Err(format!("Effected blur +{blur:#x} not stored ({floats:x?})"));
   }
   let backdrop = match floats[..] {
      [a, b] if a == blur => b,
      [a, b] if b == blur => a,
      _ => {
         return Err(format!(
            "Effected should store 2 floats, it stores {floats:x?}"
         ));
      },
   };
   let (tint, ones) = tint.ok_or("Effected tint pair not stored")?;
   if ones != ONES {
      return Err(format!("Effected tint pair is {ones:#x}, not 1.0, 1.0"));
   }
   Ok((
      EffectedLayout {
         size: 0,
         scope: scope.ok_or("Effected scope copy not found")?,
         mask: mask.ok_or("Effected mask None not found")?,
         child: child.ok_or("nothing copies the child of Effected")?,
         opacity,
         blur,
         tint,
         backdrop,
         bleed: bleed.ok_or("Effected bleed flag not found")?,
      },
      getter,
      presets,
   ))
}

fn same_presets(a: &[Preset], b: &[Preset]) -> bool {
   let sorted = |list: &[Preset]| {
      let mut list = list.to_vec();
      list.sort_unstable_by_key(|preset| (preset.at, preset.size, preset.value));
      list.dedup();
      list
   };
   sorted(a) == sorted(b)
}

fn copy_key(register: Register) -> Register {
   if register.is_gpr() {
      register.full_register()
   } else {
      register
   }
}

fn copied_constants(
   constants: &HashMap<Slot, (usize, u64)>,
   (base, from): Slot,
   at: usize,
   width: i64,
) -> Vec<Preset> {
   constants
      .iter()
      .filter(|&(&(slot, disp), _)| slot == base && (from..from + width).contains(&disp))
      .filter_map(|(&(_, disp), &(size, value))| {
         Some(Preset {
            at: at + usize::try_from(disp - from).ok()?,
            size,
            value,
         })
      })
      .collect()
}

fn presets_of(layout: &EffectedLayout, found: &[Preset]) -> Found<[Option<Preset>; PRESETS]> {
   let known = [
      (layout.scope, 16),
      (layout.mask, 8),
      (layout.child, layout::ELEMENT_SPACE),
      (layout.opacity, 4),
      (layout.blur, 4),
      (layout.tint, 8),
      (layout.backdrop, 4),
      (layout.bleed, 1),
   ];
   let mut extra = found
      .iter()
      .filter(|preset| preset.value != 0 && matches!(preset.size, 1 | 2 | 4 | 8))
      .filter(|preset| {
         !known
            .iter()
            .any(|&(off, len)| preset.at < off + len && off < preset.at + preset.size)
      })
      .copied()
      .collect::<Vec<Preset>>();
   extra.sort_unstable_by_key(|preset| preset.at);
   extra.dedup();
   if extra.len() > PRESETS
      || extra
         .iter()
         .any(|preset| preset.at + preset.size > layout.size)
   {
      return Err(format!("Effected presets do not fit: {extra:x?}"));
   }
   let mut presets = [None; PRESETS];
   for (slot, preset) in presets.iter_mut().zip(extra) {
      *slot = Some(preset);
   }
   Ok(presets)
}

fn validate(layout: EffectedLayout) -> Found<EffectedLayout> {
   if !(0x40..=layout::EFFECTED_CAP).contains(&layout.size) {
      return Err(format!("Effected can't be {:#x} bytes", layout.size));
   }
   if layout.tint != layout.opacity + 8
      || layout.backdrop != layout.opacity + 0x10
      || layout.bleed != layout.backdrop + 4
   {
      return Err(format!("Effected float fields moved: {layout:x?}"));
   }
   let spans = [
      (layout.scope, 16),
      (layout.mask, 8),
      (layout.child, layout::ELEMENT_SPACE),
      (layout.opacity, 4),
      (layout.blur, 4),
      (layout.tint, 8),
      (layout.backdrop, 4),
      (layout.bleed, 1),
   ];
   for (i, &(off, len)) in spans.iter().enumerate() {
      let end = off + len;
      if end > layout.size {
         return Err(format!(
            "Effected ends at {:#x}, before its field at +{off:#x}",
            layout.size
         ));
      }
      for &(other, other_len) in &spans[i + 1..] {
         if off < other + other_len && other < end {
            return Err(format!(
               "two fields of Effected share bytes, +{off:#x} and +{other:#x}"
            ));
         }
      }
   }
   Ok(layout)
}

#[cfg(test)]
mod tests {
   use super::*;

   const IP: usize = 0x1_496F_76B0;
   const GETTER: usize = 0x1_4D4A_32D0;
   const PAIR_AT: usize = 0x1_5187_5910;

   const NEW_FROM_EFFECTED: &[u8] = &[
      0x55, 0x56, 0x57, 0x48, 0x81, 0xEC, 0x00, 0x01, 0x00, 0x00, 0x48, 0x8D, 0xAC, 0x24, 0x80,
      0x00, 0x00, 0x00, 0x0F, 0x29, 0x7D, 0x70, 0x0F, 0x29, 0x75, 0x60, 0x48, 0xC7, 0x45, 0x58,
      0xFE, 0xFF, 0xFF, 0xFF, 0x48, 0x89, 0xCE, 0x48, 0x8D, 0x7D, 0xA0, 0x41, 0xB8, 0x98, 0x00,
      0x00, 0x00, 0x48, 0x89, 0xF9, 0xE8, 0x69, 0xE6, 0xAD, 0x07, 0x48, 0x8D, 0x4D, 0x38, 0x48,
      0x89, 0xFA, 0xE8, 0xFD, 0x62, 0xF8, 0xFF, 0x90, 0x48, 0x8D, 0x0D, 0x8D, 0x2A, 0xB7, 0x0B,
      0xE8, 0xC2, 0x96, 0x95, 0x02, 0x90, 0x0F, 0x28, 0xF0, 0x48, 0xC7, 0x45, 0xA0, 0xFF, 0xFF,
      0xFF, 0xFF, 0x48, 0x8D, 0x0D, 0x75, 0x2A, 0xB7, 0x0B, 0xE8, 0xAA, 0x96, 0x95, 0x02, 0x90,
      0x0F, 0x28, 0xF8, 0xE8, 0xAF, 0xBB, 0xDA, 0x03, 0x90, 0x0F, 0x57, 0xC0, 0xF3, 0x0F, 0x59,
      0xF8, 0xF3, 0x0F, 0x59, 0xF0, 0x0F, 0x10, 0x00, 0x0F, 0x10, 0x4D, 0x38, 0x0F, 0x10, 0x55,
      0x48, 0x0F, 0x11, 0x56, 0x50, 0x0F, 0x11, 0x4E, 0x40, 0xC7, 0x86, 0x80, 0x00, 0x00, 0x00,
      0x00, 0x00, 0x80, 0x3F, 0xC7, 0x46, 0x38, 0x00, 0x00, 0x00, 0x00, 0xF3, 0x0F, 0x11, 0xB6,
      0x84, 0x00, 0x00, 0x00, 0xF2, 0x0F, 0x10, 0x0D, 0xAF, 0xE1, 0x17, 0x08, 0xF2, 0x0F, 0x11,
      0x8E, 0x88, 0x00, 0x00, 0x00, 0x0F, 0x10, 0x4D, 0xA0, 0x0F, 0x10, 0x55, 0xB0, 0x0F, 0x11,
      0x4E, 0x10, 0x0F, 0x11, 0x56, 0x20, 0x48, 0x8B, 0x45, 0xC0, 0x48, 0x89, 0x46, 0x30, 0x48,
      0xC7, 0x46, 0x60, 0x00, 0x00, 0x00, 0x00, 0xF3, 0x0F, 0x11, 0xBE, 0x90, 0x00, 0x00, 0x00,
      0x0F, 0x57, 0xC9, 0x0F, 0x11, 0x4E, 0x70, 0xC6, 0x86, 0x94, 0x00, 0x00, 0x00, 0x00, 0x0F,
      0x11, 0x06, 0x48, 0x89, 0xF0, 0x0F, 0x28, 0x75, 0x60, 0x0F, 0x28, 0x7D, 0x70, 0x48, 0x81,
      0xC4, 0x00, 0x01, 0x00, 0x00, 0x5F, 0x5E, 0x5D, 0xC3,
   ];

   const LAYOUT: EffectedLayout = EffectedLayout {
      size:     0x98,
      scope:    0,
      mask:     0x10,
      child:    0x40,
      opacity:  0x80,
      blur:     0x84,
      tint:     0x88,
      backdrop: 0x90,
      bleed:    0x94,
   };

   fn parsed(getter: usize, pair: (usize, u64)) -> Found<(EffectedLayout, Scope, Vec<Preset>)> {
      let is_getter = |target| target == getter;
      let word = |at| (at == pair.0).then_some(pair.1);
      constructor(NEW_FROM_EFFECTED, IP, Register::RCX, is_getter, word)
   }

   #[test]
   fn the_shipped_constructor_gives_every_field() {
      let (fields, scope, presets) = parsed(GETTER, (PAIR_AT, ONES)).unwrap();
      let sized = EffectedLayout {
         size: LAYOUT.size,
         ..fields
      };
      assert_eq!((sized, scope), (LAYOUT, Scope::Getter(GETTER)));
      assert_eq!(presets_of(&LAYOUT, &presets), Ok([None; PRESETS]));
      for (getter, pair) in [
         (GETTER + 1, (PAIR_AT, ONES)),
         (GETTER, (PAIR_AT, ONES - 1)),
         (GETTER, (PAIR_AT + 8, ONES)),
      ] {
         assert!(parsed(getter, pair).is_err(), "{getter:#x} {pair:x?}");
      }
   }

   #[test]
   fn fields_neither_overlap_nor_leave_the_element() {
      let broken: [fn(&mut EffectedLayout); 6] = [
         |layout| layout.size = 0x94,
         |layout| layout.mask = 0,
         |layout| layout.scope = 8,
         |layout| layout.child = 0x78,
         |layout| layout.blur = 0x82,
         |layout| layout.bleed = 0x95,
      ];
      assert_eq!(validate(LAYOUT), Ok(LAYOUT));
      for (index, change) in broken.iter().enumerate() {
         let mut layout = LAYOUT;
         change(&mut layout);
         assert!(validate(layout).is_err(), "{index}");
      }
   }
}
