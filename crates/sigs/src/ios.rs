use std::borrow::Cow;

use phoenix_hook::{
   arm64::{
      self,
      Insn,
      cond,
   },
   image::Image,
   pattern::Pattern,
};

use crate::{
   Found,
   index::{
      Isa,
      Native,
      Op,
      Reg,
      Step,
      op::decode,
   },
   one,
};

const CSINC: Pattern = Pattern::new("?? ?? 9F 9A");

const GUEST_BOX: Pattern = Pattern::new(
   "00 03 80 52 ?? ?? ?? 94 E0 01 00 B4 E0 83 C0 3C 00 00 80 3D E8 0F 40 F9 08 08 00 F9 ?? ?? ?? \
    ?? ?? ?? ?? 91 E0 A3 00 A9 E0 23 00 91 E1 03 13 AA",
);

const HOST_BOX: Pattern = Pattern::new(
   "?? ?? ?? ?? 21 ?? ?? 91 E8 23 00 91 ?? ?? ?? 97 00 03 80 52 ?? ?? ?? 94 E0 01 00 B4",
);

pub const HOST_CALL: usize = 0x18;

pub struct Bridge {
   pub call:        usize,
   pub vtable:      usize,
   pub dispatch:    usize,
   pub host_vtable: usize,
}

pub fn bridge(image: &Image<'_>) -> Found<Bridge> {
   let calls = image
      .scan(CSINC)
      .into_iter()
      .filter_map(|at| dispatch_call(image, at).map(|dispatch| (at, dispatch)))
      .collect::<Vec<_>>();
   let [(call, dispatch)] = calls[..] else {
      return Err(format!("guest bridge matched {} times", calls.len()));
   };

   let boxes = image.scan(GUEST_BOX);
   let vtables = boxes
      .iter()
      .map(|&at| adrp_add(image, at + 28, 8))
      .collect::<Found<Vec<usize>>>()?;
   let vtable = match vtables[..] {
      [first, ref rest @ ..] if rest.iter().all(|&other| other == first) => first,
      _ => {
         return Err(format!(
            "guest vtable: {} boxing sites name {} vtables",
            boxes.len(),
            vtables.len()
         ));
      },
   };
   let entry = image
      .read_usize(vtable + dispatch)
      .ok_or("guest vtable: the dispatch slot is unmapped")?;
   if !image.is_code(entry) {
      return Err(format!(
         "guest vtable at {vtable:#x}: dispatch {entry:#x} is not code"
      ));
   }

   let host_box = one("host callbacks", &image.scan(HOST_BOX))?;
   let host_vtable = adrp_add(image, host_box, 1)?;
   let host_call = image
      .read_usize(host_vtable + HOST_CALL)
      .ok_or("host callbacks: the call slot is unmapped")?;
   if !image.is_code(host_call) {
      return Err(format!(
         "host vtable at {host_vtable:#x}: call {host_call:#x} is not code"
      ));
   }
   Ok(Bridge {
      call,
      vtable,
      dispatch,
      host_vtable,
   })
}

fn dispatch_call(image: &Image<'_>, at: usize) -> Option<usize> {
   let Insn::Csinc {
      rd: 1,
      rm: 31,
      cond: cond::NE,
      wide: true,
      ..
   } = arm64::decode(image.read_u32(at)?, at)
   else {
      return None;
   };
   let steps = decode(image, Isa::Aarch64, at.checked_sub(12)?, at + 20);
   let csinc = steps.iter().position(|step| step.at == at)?;
   let untouched = |from: usize, to: usize, reg: Reg| {
      steps[from + 1..to].iter().all(|step| step.writes & 1 << reg == 0)
   };
   let matches = (csinc + 1..csinc + 3)
      .filter_map(|load| {
         let Op::Load {
            reg: vtable,
            base,
            offset,
            size: 8,
         } = steps.get(load)?.op
         else {
            return None;
         };
         let blr = (load + 1..load + 3).find(|&blr| {
            steps.get(blr).is_some_and(|step| {
               matches!(step.native, Native::Arm64(Insn::Blr { rn }) if rn == vtable)
            })
         })?;
         let pair = steps[..csinc].iter().rposition(|step| {
            matches!(
               step.op,
               Op::LoadPair { regs: [_, second], offset: 0, size: 8, .. } if second == vtable
            )
         })?;
         (base == vtable && untouched(pair, load, vtable) && untouched(load, blr, vtable))
            .then(|| usize::try_from(offset).ok())
            .flatten()
      })
      .collect::<Vec<_>>();
   match matches[..] {
      [dispatch] => Some(dispatch),
      _ => None,
   }
}

fn adrp_add(image: &Image<'_>, at: usize, register: Reg) -> Found<usize> {
   match decode(image, Isa::Aarch64, at, at + 8)[..] {
      [
         Step {
            native: Native::Arm64(Insn::Adrp { rd, .. }),
            ..
         },
         Step {
            op: Op::Addr { reg, target },
            ..
         },
      ] if rd == register && reg == register => Ok(target),
      _ => Err(format!("{at:#x}: no adrp and add into x{register}")),
   }
}

#[must_use]
pub fn host_names(image: &Image<'_>, names: &[&str]) -> Vec<Option<u16>> {
   #[derive(Clone, Copy)]
   enum Seen {
      Not,
      Once(u16),
      Conflict,
   }

   let mut seen = vec![Seen::Not; names.len()];
   for segment in image.segments.iter().filter(|segment| segment.writable) {
      let words = segment.bytes.as_chunks::<8>().0;
      let entry = |at: usize| {
         let [low, high, number] = words.get(at..at + 3)? else {
            return None;
         };
         let number = u16::try_from(i64::from_le_bytes(*number)).ok()?;
         Some((swift_string(image, *low, *high)?, number))
      };
      for at in 0..words.len() {
         let Some((text, number)) = entry(at) else {
            continue;
         };
         if entry(at + 3).is_none() && at.checked_sub(3).and_then(entry).is_none() {
            continue;
         }
         for (name, slot) in names.iter().zip(&mut seen) {
            if name.as_bytes() != &*text {
               continue;
            }
            *slot = match *slot {
               Seen::Not => Seen::Once(number),
               Seen::Once(first) if first == number => Seen::Once(first),
               _ => Seen::Conflict,
            };
         }
      }
   }
   seen
      .into_iter()
      .map(|seen| {
         match seen {
            Seen::Once(number) => Some(number),
            Seen::Not | Seen::Conflict => None,
         }
      })
      .collect()
}

fn swift_string<'a>(image: &'a Image<'_>, low: [u8; 8], high: [u8; 8]) -> Option<Cow<'a, [u8]>> {
   if high[7] & 0xF0 == 0xE0 {
      let count = usize::from(high[7] & 0x0F);
      let mut inline = [0; 15];
      inline[..8].copy_from_slice(&low);
      inline[8..].copy_from_slice(&high[..7]);
      let (text, rest) = inline.split_at(count);
      return (rest.iter().all(|&byte| byte == 0) && text.iter().all(u8::is_ascii_graphic))
         .then(|| Cow::Owned(text.to_vec()));
   }
   let flags = u64::from_le_bytes(low);
   let object = u64::from_le_bytes(high);
   if flags >> 56 != 0xD0 || object >> 63 == 0 {
      return None;
   }
   let count = usize::try_from(flags & 0xFFFF_FFFF_FFFF).ok()?;
   let address = usize::try_from(object & 0x00FF_FFFF_FFFF_FFFF).ok()? + 32;
   (count <= 64)
      .then(|| image.read(address, count))
      .flatten()
      .map(Cow::Borrowed)
}

pub const HERMES_MAGIC: [u8; 8] = 0x1F19_03C1_03BC_1FC6_u64.to_le_bytes();

const HERMES_VERSION: u32 = 98;

const HERMES_SECTIONS: [(usize, usize); 9] = [
   (2, 12),
   (3, 4),
   (4, 4),
   (5, 4),
   (6, 8),
   (7, 1),
   (12, 1),
   (13, 1),
   (14, 8),
];

const SWITCH_EXPERIMENT: &[u8] = b"2026-11-phoenix-switch-entrypoint";

const NEW_OBJECT_LONG: u8 = 2;

pub const OBJECT_BUFFERS: usize = 8;

const CONFIGS_WITHIN: usize = 96;

const MAX_FIELDS: usize = 32;

pub struct SwitchEntrypoint {
   pub default_config: usize,
   pub enabled_config: usize,
}

pub fn switch_entrypoint(bundle: &[u8]) -> Found<SwitchEntrypoint> {
   let hermes = &Hermes::parse(bundle)?;
   let name = one(
      "phoenix switch experiment name",
      &hermes.string_ids(SWITCH_EXPERIMENT),
   )?;

   let objects = |from: usize, to: usize| {
      memchr::memchr_iter(NEW_OBJECT_LONG, &bundle[from..to])
         .filter_map(move |at| Some((from + at, hermes.object(from + at)?)))
   };
   let definitions = objects(hermes.code, bundle.len())
      .filter(|(_, fields)| fields.contains(&(&b"name"[..], Literal::String(name))))
      .map(|(at, _)| at)
      .collect::<Vec<_>>();
   let definition = one("phoenix switch experiment", &definitions)?;

   let configs = |enabled: bool| {
      objects(
         definition + 1,
         (definition + CONFIGS_WITHIN).min(bundle.len()),
      )
      .filter(|(_, fields)| {
         fields.contains(&(&b"enabled"[..], Literal::Bool(enabled)))
            && (!enabled || !fields.contains(&(&b"requiresNitro"[..], Literal::Bool(true))))
      })
      .map(|(at, _)| at + 2)
      .collect::<Vec<_>>()
   };
   Ok(SwitchEntrypoint {
      default_config: one("phoenix switch default config", &configs(false))?,
      enabled_config: one("phoenix switch enabled config", &configs(true))?,
   })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Literal {
   Bool(bool),
   String(u32),
   Other,
}

struct Hermes<'a> {
   bundle:   &'a [u8],
   strings:  &'a [u8],
   overflow: &'a [u8],
   storage:  &'a [u8],
   values:   &'a [u8],
   keys:     &'a [u8],
   shapes:   &'a [u8],
   code:     usize,
}

impl<'a> Hermes<'a> {
   fn parse(bundle: &'a [u8]) -> Found<Self> {
      if !bundle.starts_with(&HERMES_MAGIC) {
         return Err("not a hermes bundle".into());
      }
      let version = u32_at(bundle, 8).ok_or("hermes header is truncated")?;
      if version != HERMES_VERSION {
         return Err(format!("hermes bytecode version {version}"));
      }

      let mut at = 128_usize;
      let mut sections = [&bundle[..0]; 9];
      for (section, (field, size)) in sections.iter_mut().zip(HERMES_SECTIONS) {
         let len = u32_at(bundle, 32 + 4 * field)
            .and_then(|count| usize::try_from(count).ok()?.checked_mul(size))
            .ok_or("hermes header is truncated")?;
         let end = at.checked_add(len).ok_or("hermes tables overrun the bundle")?;
         *section = bundle.get(at..end).ok_or("hermes tables overrun the bundle")?;
         at = end.next_multiple_of(4);
      }
      let [_, _, _, strings, overflow, storage, values, keys, shapes] = sections;
      Ok(Self {
         bundle,
         strings,
         overflow,
         storage,
         values,
         keys,
         shapes,
         code: at.min(bundle.len()),
      })
   }

   fn string_ids(&self, text: &[u8]) -> Vec<u32> {
      (0..u32::try_from(self.strings.len() / 4).unwrap_or(u32::MAX))
         .filter(|&id| self.string(id) == Some(text))
         .collect()
   }

   fn string(&self, id: u32) -> Option<&'a [u8]> {
      let entry = u32_at(self.strings, 4 * usize::try_from(id).ok()?)?;
      if entry & 1 == 1 {
         return None;
      }
      let (offset, len) = match (entry >> 1 & 0x7F_FFFF, entry >> 24) {
         (index, 0xFF) => {
            let at = 8 * usize::try_from(index).ok()?;
            (u32_at(self.overflow, at)?, u32_at(self.overflow, at + 4)?)
         },
         small => small,
      };
      let offset = usize::try_from(offset).ok()?;
      self
         .storage
         .get(offset..offset.checked_add(usize::try_from(len).ok()?)?)
   }

   fn object(&self, at: usize) -> Option<Vec<(&'a [u8], Literal)>> {
      let shape = 8 * usize::try_from(u32_at(self.bundle, at + 2)?).ok()?;
      let values = usize::try_from(u32_at(self.bundle, at + 6)?).ok()?;
      let keys = usize::try_from(u32_at(self.shapes, shape)?).ok()?;
      let count = usize::try_from(u32_at(self.shapes, shape + 4)?).ok()?;
      if !(1..=MAX_FIELDS).contains(&count) {
         return None;
      }
      let values = literals(self.values, values, count)?;
      literals(self.keys, keys, count)?
         .into_iter()
         .zip(values)
         .map(|(key, value)| {
            match key {
               Literal::String(id) => Some((self.string(id)?, value)),
               _ => None,
            }
         })
         .collect()
   }
}

fn literals(buffer: &[u8], mut at: usize, count: usize) -> Option<Vec<Literal>> {
   let mut found = Vec::new();
   while found.len() < count {
      let tag = *buffer.get(at)?;
      let mut run = usize::from(tag & 0x0F);
      if tag & 0x80 == 0 {
         at += 1;
      } else {
         run = run << 8 | usize::from(*buffer.get(at + 1)?);
         at += 2;
      }
      if run == 0 {
         return None;
      }
      for _ in 0..run.min(count - found.len()) {
         let (literal, size) = match tag >> 4 & 7 {
            1 => (Literal::Bool(true), 0),
            2 => (Literal::Bool(false), 0),
            3 => (Literal::Other, 8),
            4 => (Literal::String(u32_at(buffer, at)?), 4),
            5 => (Literal::String(u16_at(buffer, at)?.into()), 2),
            0 | 6 => (Literal::Other, 0),
            _ => (Literal::Other, 4),
         };
         buffer.get(at..at + size)?;
         at += size;
         found.push(literal);
      }
   }
   Some(found)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
   bytes
      .get(at..)?
      .first_chunk()
      .copied()
      .map(u16::from_le_bytes)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
   bytes
      .get(at..)?
      .first_chunk()
      .copied()
      .map(u32::from_le_bytes)
}
