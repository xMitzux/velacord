use std::{
   collections::HashMap,
   ops::Range,
};

use phoenix_hook::{
   arm64::Insn,
   image::Image,
};
use serde::{
   Deserialize,
   Serialize,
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
      flow,
      thumb,
   },
   one,
};

pub const SLOT: usize = 16;

pub const BASES: usize = 4;

const PROBE_SLOTS: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorTables {
   pub table:    PointerTable,
   pub size:     usize,
   pub template: Template,
   pub cell:     ThemeCell,
   pub names:    Vec<(String, usize)>,
   pub mirrors:  Vec<PointerTable>,
}

impl ColorTables {
   #[must_use]
   pub fn stock(&self, image: &Image<'_>) -> Option<[Vec<[f32; 4]>; BASES]> {
      let [a, b, c, d] = self.table.blobs.map(|blob| {
         let bytes = image.read(blob, self.size)?;
         let words = bytes.as_chunks::<4>().0;
         Some(
            words
               .as_chunks::<4>()
               .0
               .iter()
               .map(|slot| slot.map(f32::from_le_bytes))
               .collect(),
         )
      });
      Some([a?, b?, c?, d?])
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointerTable {
   pub at:    usize,
   pub blobs: [usize; BASES],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
   pub slot: usize,
   pub base: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeCell {
   pub key:        usize,
   pub getter:     usize,
   pub base:       usize,
   pub saturation: usize,
   pub contrast:   usize,
   pub tag:        usize,
   pub colors:     usize,
}

pub fn color_tables(ix: &Index<'_>) -> Found<ColorTables> {
   if !matches!(ix.isa, Isa::Aarch64 | Isa::Thumb2) {
      return Err("mobile color tables are arm code".to_owned());
   }
   let code = code_span(ix);
   let candidates = pointer_tables(ix, &code);
   let anchored = candidates
      .iter()
      .filter_map(|table| {
         let mut sizes = copy_sizes(ix, table.at);
         sizes.sort_unstable();
         sizes.dedup();
         (!sizes.is_empty()).then_some((*table, sizes))
      })
      .collect::<Vec<_>>();
   let (table, sizes) = match &anchored[..] {
      [only] => only.clone(),
      _ => {
         return Err(format!(
            "{} of {} color pointer tables are copied from",
            anchored.len(),
            candidates.len()
         ));
      },
   };
   let size = one("color table size", &sizes)?;
   if size < SLOT || size % SLOT != 0 {
      return Err(format!("color table size {size:#x} is not whole slots"));
   }
   check_tables(ix, &code, &table, size)?;
   let mirrors = candidates
      .iter()
      .filter(|other| other.at != table.at && same_colors(ix, &code, other, &table, size))
      .copied()
      .collect::<Vec<_>>();
   let layout = cell_layout(ix, &table)?;
   let (template, cell) = template(ix, &table, &mirrors, layout)?;
   let names = names(ix, size)?;
   Ok(ColorTables {
      table,
      size,
      template,
      cell,
      names,
      mirrors,
   })
}

fn code_span(ix: &Index<'_>) -> Range<usize> {
   let listed = ix.image.functions();
   let start = listed.first().map_or(0, |&(start, _)| start);
   let end = listed.iter().map(|&(_, end)| end).max().unwrap_or(0);
   start..end
}

fn read_only(ix: &Index<'_>, code: &Range<usize>, at: usize, len: usize) -> bool {
   let Some(end) = at.checked_add(len) else {
      return false;
   };
   at.is_multiple_of(4)
      && len > 0
      && ix
         .image
         .segments
         .iter()
         .any(|segment| !segment.writable && segment.contains(at) && segment.contains(end - 1))
      && (end <= code.start || code.end <= at)
}

fn unit_floats(ix: &Index<'_>, at: usize, len: usize) -> bool {
   ix.image.read(at, len).is_some_and(|bytes| {
      bytes
         .as_chunks::<4>()
         .0
         .iter()
         .all(|&word| (0.0..=1.0).contains(&f32::from_le_bytes(word)))
   })
}

fn pointer_tables(ix: &Index<'_>, code: &Range<usize>) -> Vec<PointerTable> {
   let image = ix.image;
   let width = image.pointer_width;
   let probe = PROBE_SLOTS * SLOT;
   let blob = |at: usize| read_only(ix, code, at, probe) && unit_floats(ix, at, probe);
   let mut found = Vec::new();
   for segment in image.segments.iter().filter(|segment| !segment.executable) {
      let (mut blobs, mut run) = ([0; BASES], 0);
      for (index, at) in words(&segment.bytes, width).enumerate() {
         blobs.rotate_left(1);
         blobs[BASES - 1] = at;
         run = if blob(at) { run + 1 } else { 0 };
         if run < BASES {
            continue;
         }
         let first = image.read(blobs[0], SLOT);
         let distinct = (1..BASES).all(|i| !blobs[..i].contains(&blobs[i]));
         if distinct && blobs.iter().all(|&at| image.read(at, SLOT) == first) {
            found.push(PointerTable {
               at: segment.addr + (index + 1 - BASES) * width,
               blobs,
            });
         }
      }
   }
   found
}

fn words(bytes: &[u8], width: usize) -> impl Iterator<Item = usize> + '_ {
   bytes.chunks_exact(width).map(move |word| {
      let mut raw = [0u8; 8];
      raw[..width].copy_from_slice(word);
      usize::try_from(u64::from_le_bytes(raw)).unwrap_or(0)
   })
}

fn copy_sizes(ix: &Index<'_>, table: usize) -> Vec<usize> {
   let (Some(src), Some(len)) = (ix.isa.arg(1), ix.isa.arg(2)) else {
      return Vec::new();
   };
   let width = ix.image.pointer_width;
   let mut sizes = Vec::new();
   for func in ix.loaders(table..table + 1).iter() {
      let steps = func.steps();
      let mut loaded = false;
      flow::walk(ix.isa, &steps, |_, step, regs| {
         if let Some((reg, base, scale)) = indexed_word(ix, step)
            && reg == src
         {
            loaded = regs[usize::from(base)] == flow::Val::Addr(table) && scale == width;
            return;
         }
         if flow::calls(step) {
            if loaded && let flow::Val::Imm(value) = regs[usize::from(len)] {
               sizes.extend(usize::try_from(value));
            }
            loaded = false;
         } else if step.writes & 1 << src != 0 {
            loaded = false;
         }
      });
   }
   sizes
}

fn indexed_word(ix: &Index<'_>, step: &Step) -> Option<(Reg, Reg, usize)> {
   match step.op {
      Op::LoadIndexed {
         reg,
         base,
         scale,
         offset: 0,
         size,
         ..
      } if usize::from(size) == ix.image.pointer_width => Some((reg, base, usize::from(scale))),
      _ => None,
   }
}

fn check_tables(
   ix: &Index<'_>,
   code: &Range<usize>,
   table: &PointerTable,
   size: usize,
) -> Found<()> {
   for &blob in &table.blobs {
      if !read_only(ix, code, blob, size) || !unit_floats(ix, blob, size) {
         return Err(format!(
            "color table {blob:#x} is not {size:#x} bytes of read-only colors"
         ));
      }
   }
   let bytes = table.blobs.map(|blob| ix.image.read(blob, size));
   if (1..BASES).any(|i| bytes[..i].contains(&bytes[i])) {
      return Err(format!(
         "pointer table {:#x} repeats a color table",
         table.at
      ));
   }
   Ok(())
}

fn same_colors(
   ix: &Index<'_>,
   code: &Range<usize>,
   other: &PointerTable,
   table: &PointerTable,
   size: usize,
) -> bool {
   other
      .blobs
      .iter()
      .zip(&table.blobs)
      .all(|(&theirs, &ours)| {
         read_only(ix, code, theirs, size)
            && ix.image.read(theirs, size) == ix.image.read(ours, size)
      })
}

#[derive(Clone, Copy, Debug)]
struct Layout {
   key:    usize,
   getter: usize,
   bytes:  [usize; 3],
   tag:    usize,
   colors: usize,
}

fn cell_layout(ix: &Index<'_>, table: &PointerTable) -> Found<Layout> {
   let width = ix.image.pointer_width;
   let key = ix.isa.arg(0).ok_or("no first argument register")?;
   let mut compares = Vec::new();
   for func in ix.loaders(table.at..table.at + 1).iter() {
      let mut called = false;
      flow::walk(ix.isa, &func.steps(), |_, step, regs| {
         if !called && flow::calls(step) {
            called = true;
            if let (Op::Call(target), flow::Val::Addr(local)) = (step.op, regs[usize::from(key)]) {
               compares.push((local, target));
            }
         }
      });
   }
   compares.sort_unstable();
   compares.dedup();
   let found = compares
      .iter()
      .filter_map(|&(local, compare)| {
         let getter = ix.image.read_usize(local)?;
         if !ix.image.is_code(getter & !1) {
            return None;
         }
         let (bytes, tag, colors) = compare_reads(ix, compare, width).ok()?;
         Some((local, getter, bytes, tag, colors))
      })
      .collect::<Vec<_>>();
   let [(key, getter, bytes, tag, colors)] = found[..] else {
      return Err(format!(
         "{} of {} first calls from color table loaders read a theme cell",
         found.len(),
         compares.len()
      ));
   };
   Ok(Layout {
      key,
      getter,
      bytes,
      tag,
      colors,
   })
}

fn compare_reads(
   ix: &Index<'_>,
   compare: usize,
   width: usize,
) -> Found<([usize; 3], usize, usize)> {
   let mut steps = ix.func(compare)?.steps();
   for step in &mut steps {
      if let Native::Arm64(Insn::Writeback { rn, .. }) = step.native {
         step.writes |= 1 << rn;
      }
   }
   let mut loads = Vec::new();
   flow::walk_returned(ix.isa, &steps, |_, step, regs| {
      let mut load = |base: Reg, offset: isize, size: u8, reg: Reg| {
         if let flow::Val::Returned(at) = regs[usize::from(base)]
            && let Some(at) = at
               .checked_add(offset)
               .and_then(|at| usize::try_from(at).ok())
         {
            loads.push((at, usize::from(size), reg));
         }
      };
      match step.op {
         Op::Load {
            reg,
            base,
            offset,
            size,
         } => load(base, offset, size, reg),
         Op::LoadPair {
            regs: [first, second],
            base,
            offset,
            size,
         } => {
            load(base, offset, size, first);
            load(base, offset + isize::from(size), size, second);
         },
         _ => {},
      }
   });
   let mut bytes = loads
      .iter()
      .filter(|&&(_, size, _)| size == 1)
      .map(|&(offset, ..)| offset)
      .collect::<Vec<usize>>();
   bytes.sort_unstable();
   bytes.dedup();
   let bytes = <[usize; 3]>::try_from(bytes)
      .map_err(|bytes| format!("cell compare {compare:#x} reads {} key bytes", bytes.len()))?;
   let past = bytes[2];
   let words = |keep: &dyn Fn(usize, Reg) -> bool| {
      let mut found = loads
         .iter()
         .filter(|&&(offset, size, reg)| size == width && offset > past && keep(offset, reg))
         .map(|&(offset, ..)| offset)
         .collect::<Vec<usize>>();
      found.sort_unstable();
      found.dedup();
      found
   };
   let colors = one("cell colors pointer", &words(&|_, reg| reg == 1))?;
   let tag = one("cell tag", &words(&|offset, _| offset < colors))?;
   Ok((bytes, tag, colors))
}

fn template(
   ix: &Index<'_>,
   table: &PointerTable,
   mirrors: &[PointerTable],
   layout: Layout,
) -> Found<(Template, ThemeCell)> {
   const DEFAULT: u8 = 100;
   let image = ix.image;
   let width = image.pointer_width;
   let tables = std::iter::once(table)
      .chain(mirrors)
      .map(|table| table.at..table.at + BASES * width)
      .collect::<Vec<_>>();
   let mut found = Vec::new();
   for (base, &blob) in table.blobs.iter().enumerate() {
      for slot in image.pointers_to(blob) {
         if tables.iter().any(|words| words.contains(&slot)) {
            continue;
         }
         let Some(record) = slot.checked_sub(layout.colors) else {
            continue;
         };
         if image.read_usize(record + layout.tag) != Some(0) {
            continue;
         }
         let bytes = layout.bytes.map(|offset| {
            image
               .read(record + offset, 1)
               .and_then(|byte| byte.first().copied())
         });
         let at_base = layout
            .bytes
            .iter()
            .zip(bytes)
            .filter(|&(_, byte)| byte.map(usize::from) == Some(base))
            .map(|(&offset, _)| offset)
            .collect::<Vec<usize>>();
         let defaults = bytes.iter().filter(|&&byte| byte == Some(DEFAULT)).count();
         if let [at] = at_base[..]
            && defaults == 2
         {
            found.push((slot, base, at));
         }
      }
   }
   let (slot, base, at) = one("theme cell template", &found)?;
   let mut rest = layout.bytes.into_iter().filter(|&offset| offset != at);
   let (Some(saturation), Some(contrast)) = (rest.next(), rest.next()) else {
      return Err("theme cell template has no saturation and contrast".to_owned());
   };
   Ok((Template { slot, base }, ThemeCell {
      key: layout.key,
      getter: layout.getter,
      base: at,
      saturation,
      contrast,
      tag: layout.tag,
      colors: layout.colors,
   }))
}

struct Record {
   at:     usize,
   name:   String,
   getter: usize,
}

fn names(ix: &Index<'_>, size: usize) -> Found<Vec<(String, usize)>> {
   let records = records(ix);
   let slot =
      |getter: usize| getter_offset(ix, getter).filter(|&at| at % SLOT == 0 && at + SLOT <= size);
   let width = ix.image.pointer_width;
   let mut names = HashMap::<String, usize>::new();
   let mut start = 0;
   while start + 1 < records.len() {
      let stride = records[start + 1].at - records[start].at;
      let mut end = start + 1;
      while end + 1 < records.len() && records[end + 1].at - records[end].at == stride {
         end += 1;
      }
      let run = &records[start..=end];
      start = end;
      if !(3 * width..=0x400).contains(&stride) {
         continue;
      }
      let offsets = run
         .iter()
         .map(|record| slot(record.getter))
         .collect::<Vec<_>>();
      if offsets.iter().filter(|offset| offset.is_some()).count() * 2 <= run.len() {
         continue;
      }
      for (record, offset) in run.iter().zip(offsets) {
         let offset = offset.ok_or_else(|| {
            format!(
               "{} at {:#x} has no slot getter at {:#x}",
               record.name, record.at, record.getter
            )
         })?;
         if names
            .insert(record.name.clone(), offset)
            .is_some_and(|other| other != offset)
         {
            return Err(format!("{} names two slots", record.name));
         }
      }
   }
   if names.is_empty() {
      return Err("no slot name tables".to_owned());
   }
   let mut names = names.into_iter().collect::<Vec<_>>();
   names.sort_unstable_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
   Ok(names)
}

fn records(ix: &Index<'_>) -> Vec<Record> {
   let image = ix.image;
   let width = image.pointer_width;
   let snake = |bytes: &[u8]| {
      bytes.first().is_some_and(u8::is_ascii_lowercase)
         && bytes.contains(&b'_')
         && bytes
            .iter()
            .all(|&byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
   };
   let mut found = Vec::new();
   for segment in image.segments.iter().filter(|segment| !segment.executable) {
      let words = words(&segment.bytes, width).collect::<Vec<usize>>();
      for (index, window) in words.windows(3).enumerate() {
         let &[ptr, len, getter] = window else {
            continue;
         };
         if !(3..=96).contains(&len) || !image.is_code(getter & !1) {
            continue;
         }
         if let Some(bytes) = image.read(ptr, len)
            && snake(bytes)
         {
            found.push(Record {
               at: segment.addr + index * width,
               name: String::from_utf8_lossy(bytes).into_owned(),
               getter,
            });
         }
      }
   }
   found.sort_unstable_by_key(|record| record.at);
   found
}

fn getter_offset(ix: &Index<'_>, getter: usize) -> Option<usize> {
   match ix.isa {
      Isa::Aarch64 => arm64_getter(ix, getter),
      Isa::Thumb2 => thumb_getter(ix, getter & !1),
      #[cfg(desktop_locators)]
      Isa::X86_64 { .. } => None,
   }
}

fn arm64_getter(ix: &Index<'_>, mut at: usize) -> Option<usize> {
   const RET: u32 = 0xD65F_03C0;
   for _ in 0..2 {
      let word = |n: usize| at.checked_add(4 * n).and_then(|at| ix.image.read_u32(at));
      let (first, second) = (word(0)?, word(1)?);
      if first & 0xFF80_03FF == 0x9100_0000 && second == RET {
         let imm = ((first >> 10) & 0xFFF) as usize;
         return Some(if first & 1 << 22 != 0 { imm << 12 } else { imm });
      }
      if first & 0x7F80_0000 == 0x5280_0000
         && second == 0x8B00_0000 | (first & 0x1F) << 16
         && word(2)? == RET
      {
         let shift = 16 * ((first >> 21) & 3);
         return Some((((first >> 5) & 0xFFFF) as usize) << shift);
      }
      if first & 0xFC00_0000 == 0x1400_0000 {
         let words = (((first & 0x03FF_FFFF) << 6).cast_signed() >> 6) as isize;
         at = at.checked_add_signed(words * 4)?;
         continue;
      }
      return None;
   }
   None
}

fn thumb_getter(ix: &Index<'_>, at: usize) -> Option<usize> {
   const BX_LR: u32 = 0x4770;
   let half = |n: usize| {
      ix.image
         .read(at.checked_add(2 * n)?, 2)
         .map(|bytes| u32::from(u16::from_le_bytes([bytes[0], bytes[1]])))
   };
   let first = half(0)?;
   if first & 0xFF00 == 0x3000 && half(1)? == BX_LR {
      return Some((first & 0xFF) as usize);
   }
   let second = half(1)?;
   let imm12 = ((first >> 10) & 1) << 11 | ((second >> 12) & 7) << 8 | (second & 0xFF);
   let (rd, rn) = ((second >> 8) & 0xF, first & 0xF);
   let wide_to_r0 = second & 0x8000 == 0 && rd == 0 && rn == 0;
   if first & 0xFBE0 == 0xF100 && wide_to_r0 && half(2)? == BX_LR {
      return Some(thumb::expand(imm12) as usize);
   }
   if first & 0xFBF0 == 0xF200 && wide_to_r0 && half(2)? == BX_LR {
      return Some(imm12 as usize);
   }
   if first & 0xFBF0 == 0xF240 && second & 0x8000 == 0 {
      let reg = (second >> 8) & 0xF;
      let imm16 = (first & 0xF) << 12 | imm12;
      if half(2)? == 0x4400 | reg << 3 && half(3)? == BX_LR {
         return Some(imm16 as usize);
      }
   }
   None
}

#[cfg(test)]
mod tests {
   use std::borrow::Cow;

   use phoenix_hook::image::{
      DataHits,
      Format,
      Image,
      Segment,
   };

   use super::*;

   fn code(code: &[u8], width: usize) -> Image<'static> {
      Image {
         path:            "test".to_owned(),
         format:          Format::Elf,
         build_id:        None,
         segments:        vec![Segment {
            addr:       0x1000,
            bytes:      Cow::Owned(code.to_vec()),
            executable: true,
            writable:   false,
         }],
         eh_frame_hdr:    None,
         arm_exidx:       None,
         pdata:           None,
         pointer_width:   width,
         function_starts: None,
         data_hits:       DataHits::default(),
      }
   }

   fn offset_of(isa: Isa, bytes: &[u8]) -> Option<usize> {
      let (width, thumb) = if isa == Isa::Thumb2 { (4, 1) } else { (8, 0) };
      let image = code(bytes, width);
      getter_offset(&Index::new(&image, isa), 0x1000 | thumb)
   }

   fn arm64(words: &[u32]) -> Vec<u8> {
      words.iter().flat_map(|word| word.to_le_bytes()).collect()
   }

   fn thumb(halves: &[u16]) -> Vec<u8> {
      halves.iter().flat_map(|half| half.to_le_bytes()).collect()
   }

   const RET: u32 = 0xD65F_03C0;

   #[test]
   fn arm64_getters_give_their_slot() {
      assert_eq!(
         offset_of(Isa::Aarch64, &arm64(&[0x9102_8000, RET])),
         Some(0xA0)
      );
      assert_eq!(
         offset_of(Isa::Aarch64, &arm64(&[0x5282_1808, 0x8B08_0000, RET])),
         Some(0x10C0)
      );
      assert_eq!(
         offset_of(Isa::Aarch64, &arm64(&[0x1400_0002, 0, 0x9102_8000, RET])),
         Some(0xA0)
      );
      assert_eq!(offset_of(Isa::Aarch64, &arm64(&[0x9102_8020, RET])), None);
   }

   #[test]
   fn thumb_getters_give_their_slot() {
      assert_eq!(
         offset_of(Isa::Thumb2, &thumb(&[0x30A0, 0x4770])),
         Some(0xA0)
      );
      assert_eq!(
         offset_of(Isa::Thumb2, &thumb(&[0xF500, 0x70B0, 0x4770])),
         Some(0x160)
      );
      assert_eq!(
         offset_of(Isa::Thumb2, &thumb(&[0xF241, 0x01C0, 0x4408, 0x4770])),
         Some(0x10C0)
      );
      assert_eq!(offset_of(Isa::Thumb2, &thumb(&[0x31A0, 0x4770])), None);
   }
}
