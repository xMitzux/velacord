use std::ops::Range;

use crate::image::{
   Format,
   Image,
};

pub type Reg = u8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Insn {
   Adrp {
      rd:   Reg,
      page: usize,
   },
   Adr {
      rd:     Reg,
      target: usize,
   },
   AddImm {
      rd:  Reg,
      rn:  Reg,
      imm: usize,
   },
   CmpImm {
      rn:   Reg,
      imm:  usize,
      wide: bool,
   },
   CmnImm {
      rn:   Reg,
      imm:  usize,
      wide: bool,
   },
   CmpReg {
      rn:   Reg,
      rm:   Reg,
      wide: bool,
   },
   Load {
      rt:     Reg,
      rn:     Reg,
      offset: usize,
      size:   usize,
   },
   LoadReg {
      rt:   Reg,
      rn:   Reg,
      rm:   Reg,
      size: usize,
   },
   Store {
      rt:     Reg,
      rn:     Reg,
      offset: usize,
      size:   usize,
   },
   MovZ {
      rd:   Reg,
      imm:  u64,
      wide: bool,
   },
   MovK {
      rd:    Reg,
      imm:   u16,
      shift: u8,
      wide:  bool,
   },
   MovN {
      rd:   Reg,
      imm:  u64,
      wide: bool,
   },
   Bic {
      rd:   Reg,
      rn:   Reg,
      rm:   Reg,
      wide: bool,
   },
   MovReg {
      rd:   Reg,
      rm:   Reg,
      wide: bool,
   },
   Cset {
      rd:   Reg,
      cond: u8,
   },
   Csinc {
      rd:   Reg,
      rn:   Reg,
      rm:   Reg,
      cond: u8,
      wide: bool,
   },
   Bl {
      target: usize,
   },
   B {
      target: usize,
   },
   BCond {
      cond:   u8,
      target: usize,
   },
   Cbz {
      rt:      Reg,
      nonzero: bool,
      target:  usize,
   },
   Tbz {
      rt:      Reg,
      bit:     u8,
      nonzero: bool,
      target:  usize,
   },
   Writeback {
      rt:   Reg,
      rn:   Reg,
      imm:  isize,
      load: bool,
   },
   LdAdd {
      rs:   Reg,
      rt:   Reg,
      rn:   Reg,
      size: usize,
   },
   Ret,
   Br {
      rn: Reg,
   },
   Blr {
      rn: Reg,
   },
   Other(u32),
}

pub mod cond {
   pub const EQ: u8 = 0;
   pub const NE: u8 = 1;
}

const fn sign_extend(value: u32, bits: u32) -> isize {
   let shift = 32 - bits;
   (((value << shift).cast_signed()) >> shift) as isize
}

const fn rel(pc: usize, imm: u32, bits: u32) -> usize {
   pc.wrapping_add_signed(sign_extend(imm, bits) * 4)
}

#[must_use]
#[expect(
   clippy::too_many_lines,
   clippy::cast_possible_truncation,
   reason = "one arm per instruction form, each field masked to its width before the cast"
)]
pub fn decode(word: u32, pc: usize) -> Insn {
   let rd = (word & 0x1F) as Reg;
   let rn = ((word >> 5) & 0x1F) as Reg;
   let wide = word >> 31 == 1;
   match word {
      _ if word == 0xD65F_03C0 => Insn::Ret,
      _ if word & 0xFFFF_FC1F == 0xD61F_0000 => Insn::Br { rn },
      _ if word & 0xFFFF_FC1F == 0xD63F_0000 => Insn::Blr { rn },
      _ if word & 0x3F20_FC00 == 0x3820_0000 => {
         Insn::LdAdd {
            rs: ((word >> 16) & 0x1F) as Reg,
            rt: rd,
            rn,
            size: 1 << (word >> 30),
         }
      },
      _ if word & 0x9F00_0000 == 0x9000_0000 => {
         let immlo = (word >> 29) & 3;
         let immhi = (word >> 5) & 0x7_FFFF;
         let imm = sign_extend((immhi << 2) | immlo, 21) << 12;
         Insn::Adrp {
            rd,
            page: (pc & !0xFFF).wrapping_add_signed(imm),
         }
      },
      _ if word & 0x9F00_0000 == 0x1000_0000 => {
         let immlo = (word >> 29) & 3;
         let immhi = (word >> 5) & 0x7_FFFF;
         Insn::Adr {
            rd,
            target: pc.wrapping_add_signed(sign_extend((immhi << 2) | immlo, 21)),
         }
      },
      _ if word & 0x7F80_0000 == 0x1100_0000 => {
         let shift = (word >> 22) & 1;
         let imm = ((word >> 10) & 0xFFF) as usize;
         Insn::AddImm {
            rd,
            rn,
            imm: imm << (12 * shift),
         }
      },
      _ if word & 0x7F80_0000 == 0x7100_0000 && rd == 31 => {
         let shift = (word >> 22) & 1;
         let imm = ((word >> 10) & 0xFFF) as usize;
         Insn::CmpImm {
            rn,
            imm: imm << (12 * shift),
            wide,
         }
      },
      _ if word & 0x7F80_0000 == 0x3100_0000 && rd == 31 => {
         let shift = (word >> 22) & 1;
         let imm = ((word >> 10) & 0xFFF) as usize;
         Insn::CmnImm {
            rn,
            imm: imm << (12 * shift),
            wide,
         }
      },
      _ if word & 0x7FE0_FC00 == 0x6B00_0000 && rd == 31 => {
         Insn::CmpReg {
            rn,
            rm: ((word >> 16) & 0x1F) as Reg,
            wide,
         }
      },
      _ if word & 0x3B20_0400 == 0x3800_0400 => {
         Insn::Writeback {
            rt: rd,
            rn,
            imm: sign_extend((word >> 12) & 0x1FF, 9),
            load: (word >> 22) & 1 == 1,
         }
      },
      _ if word & 0x3B00_0000 == 0x3900_0000 && (word >> 26) & 1 == 0 => {
         let size = 1usize << (word >> 30);
         let opc = (word >> 22) & 3;
         let offset = ((word >> 10) & 0xFFF) as usize * size;
         match opc {
            0 => {
               Insn::Store {
                  rt: rd,
                  rn,
                  offset,
                  size,
               }
            },
            1 => {
               Insn::Load {
                  rt: rd,
                  rn,
                  offset,
                  size,
               }
            },
            _ => Insn::Other(word),
         }
      },
      _ if word & 0x7F80_0000 == 0x5280_0000 => {
         let hw = (word >> 21) & 3;
         Insn::MovZ {
            rd,
            imm: u64::from((word >> 5) & 0xFFFF) << (16 * hw),
            wide,
         }
      },
      _ if word & 0x7F80_0000 == 0x7280_0000 => {
         Insn::MovK {
            rd,
            imm: ((word >> 5) & 0xFFFF) as u16,
            shift: (16 * ((word >> 21) & 3)) as u8,
            wide,
         }
      },
      _ if word & 0x7F80_0000 == 0x1280_0000 => {
         let hw = (word >> 21) & 3;
         Insn::MovN {
            rd,
            imm: u64::from((word >> 5) & 0xFFFF) << (16 * hw),
            wide,
         }
      },
      _ if word & 0x3FE0_0C00 == 0x3860_0800 => {
         Insn::LoadReg {
            rt: rd,
            rn,
            rm: ((word >> 16) & 0x1F) as Reg,
            size: 1 << (word >> 30),
         }
      },
      _ if word & 0x7FE0_FC00 == 0x0A20_0000 => {
         Insn::Bic {
            rd,
            rn,
            rm: ((word >> 16) & 0x1F) as Reg,
            wide,
         }
      },
      _ if word & 0x7FE0_FFE0 == 0x2A00_03E0 => {
         Insn::MovReg {
            rd,
            rm: ((word >> 16) & 0x1F) as Reg,
            wide,
         }
      },
      _ if word & 0x7FFF_0FE0 == 0x1A9F_07E0 => {
         Insn::Cset {
            rd,
            cond: (((word >> 12) & 0xF) ^ 1) as u8,
         }
      },
      _ if word & 0x7FE0_0C00 == 0x1A80_0400 => {
         Insn::Csinc {
            rd,
            rn,
            rm: ((word >> 16) & 0x1F) as Reg,
            cond: ((word >> 12) & 0xF) as u8,
            wide,
         }
      },
      _ if word & 0xFC00_0000 == 0x9400_0000 => {
         Insn::Bl {
            target: rel(pc, word & 0x03FF_FFFF, 26),
         }
      },
      _ if word & 0xFC00_0000 == 0x1400_0000 => {
         Insn::B {
            target: rel(pc, word & 0x03FF_FFFF, 26),
         }
      },
      _ if word & 0xFF00_0010 == 0x5400_0000 => {
         Insn::BCond {
            cond:   (word & 0xF) as u8,
            target: rel(pc, (word >> 5) & 0x7_FFFF, 19),
         }
      },
      _ if word & 0x7E00_0000 == 0x3400_0000 => {
         Insn::Cbz {
            rt:      rd,
            nonzero: (word >> 24) & 1 == 1,
            target:  rel(pc, (word >> 5) & 0x7_FFFF, 19),
         }
      },
      _ if word & 0x7E00_0000 == 0x3600_0000 => {
         Insn::Tbz {
            rt:      rd,
            bit:     (((word >> 31) << 5) | ((word >> 19) & 0x1F)) as u8,
            nonzero: (word >> 24) & 1 == 1,
            target:  rel(pc, (word >> 5) & 0x3FFF, 14),
         }
      },
      _ => Insn::Other(word),
   }
}

pub fn decode_all(code: &[u8], pc: usize) -> impl Iterator<Item = (usize, Insn)> + '_ {
   code
      .as_chunks::<4>()
      .0
      .iter()
      .enumerate()
      .map(move |(at, &word)| {
         let addr = pc + at * 4;
         let word = u32::from_le_bytes(word);
         (addr, decode(word, addr))
      })
}

#[must_use]
pub fn disasm(code: &[u8], pc: usize, count: usize) -> Vec<(usize, String)> {
   code
      .as_chunks::<4>()
      .0
      .iter()
      .take(count)
      .enumerate()
      .map(|(i, &bytes)| {
         let addr = pc + i * 4;
         let word = u32::from_le_bytes(bytes);
         (addr, format_insn(word, addr))
      })
      .collect()
}

#[expect(
   clippy::too_many_lines,
   reason = "one arm per decoded instruction form"
)]
fn format_insn(word: u32, pc: usize) -> String {
   let x = |r: Reg, wide: bool| {
      match (r, wide) {
         (31, true) => "xzr".to_owned(),
         (31, false) => "wzr".to_owned(),
         (_, true) => format!("x{r}"),
         (_, false) => format!("w{r}"),
      }
   };
   let sp = |r: Reg| {
      if r == 31 {
         "sp".to_owned()
      } else {
         format!("x{r}")
      }
   };
   let cond_name = |c: u8| {
      match c {
         0 => "eq",
         1 => "ne",
         2 => "hs",
         3 => "lo",
         4 => "mi",
         5 => "pl",
         6 => "vs",
         7 => "vc",
         8 => "hi",
         9 => "ls",
         10 => "ge",
         11 => "lt",
         12 => "gt",
         13 => "le",
         14 => "al",
         _ => "nv",
      }
   };
   let width = |size: usize| match size {
      1 => ("b", false),
      2 => ("h", false),
      4 => ("", false),
      _ => ("", true),
   };
   match decode(word, pc) {
      Insn::Adrp { rd, page } => format!("adrp {}, {page:#x}", x(rd, true)),
      Insn::Adr { rd, target } => format!("adr {}, {target:#x}", x(rd, true)),
      Insn::AddImm { rd, rn, imm } => format!("add {}, {}, #{imm:#x}", sp(rd), sp(rn)),
      Insn::CmpImm { rn, imm, wide } => format!("cmp {}, #{imm:#x}", x(rn, wide)),
      Insn::CmnImm { rn, imm, wide } => format!("cmn {}, #{imm:#x}", x(rn, wide)),
      Insn::CmpReg { rn, rm, wide } => format!("cmp {}, {}", x(rn, wide), x(rm, wide)),
      Insn::Load {
         rt,
         rn,
         offset,
         size,
      } => {
         let (suffix, wide) = width(size);
         format!("ldr{suffix} {}, [{}, #{offset:#x}]", x(rt, wide), sp(rn))
      },
      Insn::Store {
         rt,
         rn,
         offset,
         size,
      } => {
         let (suffix, wide) = width(size);
         format!("str{suffix} {}, [{}, #{offset:#x}]", x(rt, wide), sp(rn))
      },
      Insn::LoadReg { rt, rn, rm, size } => {
         let (suffix, wide) = width(size);
         format!("ldr{suffix} {}, [{}, {}]", x(rt, wide), sp(rn), x(rm, true))
      },
      Insn::LdAdd { rs, rt, rn, size } => {
         let (suffix, wide) = width(size);
         format!("ldadd{suffix} {}, {}, [{}]", x(rs, wide), x(rt, wide), sp(rn))
      },
      Insn::MovZ { rd, imm, wide } => format!("mov {}, #{imm:#x}", x(rd, wide)),
      Insn::MovK {
         rd,
         imm,
         shift,
         wide,
      } => format!("movk {}, #{imm:#x}, lsl #{shift}", x(rd, wide)),
      Insn::MovN { rd, imm, wide } => format!("movn {}, #{imm:#x}", x(rd, wide)),
      Insn::Bic { rd, rn, rm, wide } => {
         format!("bic {}, {}, {}", x(rd, wide), x(rn, wide), x(rm, wide))
      },
      Insn::MovReg { rd, rm, wide } => format!("mov {}, {}", x(rd, wide), x(rm, wide)),
      Insn::Cset { rd, cond } => format!("cset {}, {}", x(rd, false), cond_name(cond)),
      Insn::Csinc {
         rd,
         rn,
         rm,
         cond,
         wide,
      } => {
         format!(
            "csinc {}, {}, {}, {}",
            x(rd, wide),
            x(rn, wide),
            x(rm, wide),
            cond_name(cond)
         )
      },
      Insn::Bl { target } => format!("bl {target:#x}"),
      Insn::B { target } => format!("b {target:#x}"),
      Insn::BCond { cond, target } => format!("b.{} {target:#x}", cond_name(cond)),
      Insn::Cbz {
         rt,
         nonzero,
         target,
      } => {
         let op = if nonzero { "cbnz" } else { "cbz" };
         format!("{op} x{rt}, {target:#x}")
      },
      Insn::Tbz {
         rt,
         bit,
         nonzero,
         target,
      } => {
         let op = if nonzero { "tbnz" } else { "tbz" };
         format!("{op} x{rt}, #{bit}, {target:#x}")
      },
      Insn::Writeback { rt, rn, imm, load } => {
         let op = if load { "ldr" } else { "str" };
         format!("{op} x{rt}, [{}, #{imm:#x}]!", sp(rn))
      },
      Insn::Ret => "ret".to_owned(),
      Insn::Br { rn } => format!("br {}", x(rn, true)),
      Insn::Blr { rn } => format!("blr {}", x(rn, true)),
      Insn::Other(w) => format!(".word {w:#010x}"),
   }
}

#[must_use]
pub fn function(image: &Image<'_>, addr: usize) -> Option<(usize, Vec<(usize, Insn)>)> {
   let (start, end) = image.function_bounds(addr)?;
   let code = image.read(start, end - start)?;
   Some((start, decode_all(code, start).collect()))
}

const PAIR_REACH: usize = 12;

const CHUNK_WORDS: usize = 1 << 21;

struct RefIndex {
   base:       usize,
   exec_bytes: usize,
   refs:       Vec<u64>,
}

static REF_INDEX: std::sync::Mutex<Option<RefIndex>> = std::sync::Mutex::new(None);

fn exec_summary(image: &Image<'_>) -> Option<(usize, usize, usize)> {
   let base = image.segments.iter().map(|seg| seg.addr).min()?;
   let mut exec_bytes = 0usize;
   let mut max_end = base;
   for seg in &image.segments {
      if seg.executable {
         exec_bytes = exec_bytes.saturating_add(seg.bytes.len());
      }
      max_end = max_end.max(seg.addr.saturating_add(seg.bytes.len()));
   }
   if exec_bytes < (1 << 20) || max_end.saturating_sub(base) > u32::MAX as usize {
      return None;
   }
   Some((base, exec_bytes, max_end))
}

fn with_index<T>(image: &Image<'_>, f: impl FnOnce(&RefIndex) -> T) -> Option<T> {
   let (base, exec_bytes, max_end) = exec_summary(image)?;
   let mut guard = REF_INDEX
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
   let matches = guard
      .as_ref()
      .is_some_and(|idx| idx.base == base && idx.exec_bytes == exec_bytes);
   if !matches {
      let refs = build_ref_index(image, base, max_end)?;
      *guard = Some(RefIndex {
         base,
         exec_bytes,
         refs,
      });
   }
   Some(f(guard.as_ref()?))
}

fn indexed_ranges(image: &Image<'_>, targets: &[Range<usize>]) -> Option<Vec<(usize, usize)>> {
   with_index(image, |idx| {
      let mut out = Vec::new();
      for range in targets {
         if range.is_empty() || range.end <= idx.base {
            continue;
         }
         let low = u64::try_from(range.start.saturating_sub(idx.base))
            .unwrap_or(u64::MAX)
            .min(u64::from(u32::MAX));
         let high = u64::try_from((range.end - 1).saturating_sub(idx.base))
            .unwrap_or(u64::MAX)
            .min(u64::from(u32::MAX));
         let start = idx.refs.partition_point(|&r| (r >> 32) < low);
         let end = idx.refs.partition_point(|&r| (r >> 32) <= high);
         out.extend(idx.refs[start..end].iter().map(|&r| {
            (
               idx.base + (r & 0xFFFF_FFFF) as usize,
               idx.base + (r >> 32) as usize,
            )
         }));
      }
      out
   })
}

fn scan_chunk_refs(
   segment_addr: usize,
   words: &[[u8; 4]],
   from: usize,
   to: usize,
   veneer: &(dyn Fn(usize) -> Option<usize> + Sync),
   mut on_ref: impl FnMut(usize, usize),
) {
   let mut pages = [(usize::MAX, 0usize); 32];
   let warm = from.saturating_sub(PAIR_REACH);
   for (offset, &raw) in words[warm..to].iter().enumerate() {
      let index = warm + offset;
      let pc = segment_addr + index * 4;
      let word = u32::from_le_bytes(raw);
      let paired = |rn: Reg, imm: usize| {
         let (at, page) = pages[usize::from(rn)];
         (at != usize::MAX && index - at <= PAIR_REACH).then(|| page.wrapping_add(imm))
      };
      let target = match decode(word, pc) {
         Insn::Adrp { rd, page } => {
            pages[usize::from(rd)] = (index, page);
            None
         },
         Insn::AddImm { rn, imm, .. } => paired(rn, imm),
         Insn::Load { rn, offset, .. } | Insn::Store { rn, offset, .. } => paired(rn, offset),
         Insn::Adr { target, .. } | Insn::Bl { target } | Insn::B { target } => Some(target),
         _ => None,
      };
      if index >= from
         && let Some(target) = target
      {
         on_ref(pc, target);
         if matches!(decode(word, pc), Insn::Bl { .. } | Insn::B { .. })
            && let Some(behind) = veneer(target)
         {
            on_ref(pc, behind);
         }
      }
   }
}

fn veneer_target(image: &Image<'_>, target: usize) -> Option<usize> {
   if image.function_starts.is_some() {
      return None;
   }
   if image.format == Format::Pe {
      return thunk_target(image, target);
   }
   let word = u32::from_le_bytes(image.read(target, 4)?.try_into().ok()?);
   match decode(word, target) {
      Insn::B { target: behind } if behind != target => Some(behind),
      _ => None,
   }
}

#[must_use]
pub fn thunk_target(image: &Image<'_>, target: usize) -> Option<usize> {
   let word = |at: usize| Some(u32::from_le_bytes(image.read(at, 4)?.try_into().ok()?));
   let Insn::Adrp { rd, page } = decode(word(target)?, target) else {
      return None;
   };
   let Insn::AddImm { rd: added, rn, imm } = decode(word(target + 4)?, target + 4) else {
      return None;
   };
   let Insn::Br { rn: branch } = decode(word(target + 8)?, target + 8) else {
      return None;
   };
   (matches!(rd, 16 | 17) && added == rd && rn == rd && branch == rd).then(|| page + imm)
}

fn build_ref_index(image: &Image<'_>, base: usize, max_end: usize) -> Option<Vec<u64>> {
   let veneer = |target: usize| veneer_target(image, target);
   let veneer: &(dyn Fn(usize) -> Option<usize> + Sync) = &veneer;
   let mut runs = Vec::new();
   for segment in image.segments.iter().filter(|segment| segment.executable) {
      let words = segment.bytes.as_chunks::<4>().0;
      let chunks = words.len().div_ceil(CHUNK_WORDS);
      let parts: Option<Vec<Vec<u64>>> = std::thread::scope(|scope| {
         #[expect(
            clippy::needless_collect,
            reason = "spawn every chunk worker before joining"
         )]
         let handles: Vec<_> = (0..chunks)
            .map(|chunk| {
               scope.spawn(move || {
                  let start = chunk * CHUNK_WORDS;
                  let end = (start + CHUNK_WORDS).min(words.len());
                  let mut found = Vec::new();
                  scan_chunk_refs(segment.addr, words, start, end, veneer, |pc, target| {
                     if target >= base
                        && target < max_end
                        && pc >= base
                        && let (Ok(t_rva), Ok(s_rva)) =
                           (u32::try_from(target - base), u32::try_from(pc - base))
                     {
                        found.push((u64::from(t_rva) << 32) | u64::from(s_rva));
                     }
                  });
                  found.sort_unstable();
                  found
               })
            })
            .collect();
         handles
            .into_iter()
            .map(|handle| handle.join().ok())
            .collect()
      });
      runs.extend(parts?);
   }
   Some(crate::sorted::join(runs))
}

#[must_use]
pub fn code_refs(image: &Image<'_>, targets: &[Range<usize>]) -> Vec<(usize, usize)> {
   if targets.is_empty() {
      return Vec::new();
   }
   if let Some(found) = indexed_ranges(image, targets) {
      return found;
   }
   let wanted = |target: &usize| {
      targets
         .get(targets.partition_point(|range| range.end <= *target))
         .is_some_and(|range| range.contains(target))
   };
   let threads = std::thread::available_parallelism().map_or(1, usize::from);
   let veneer = |target: usize| veneer_target(image, target);
   let veneer: &(dyn Fn(usize) -> Option<usize> + Sync) = &veneer;
   let mut found = Vec::new();
   for segment in image.segments.iter().filter(|segment| segment.executable) {
      let words = segment.bytes.as_chunks::<4>().0;
      let chunk = words.len().div_ceil(threads).max(PAIR_REACH);
      std::thread::scope(|scope| {
         let handles: Vec<_> = (0..words.len())
            .step_by(chunk)
            .map(|from| {
               scope.spawn(move || {
                  let to = (from + chunk).min(words.len());
                  let mut part = Vec::new();
                  scan_chunk_refs(segment.addr, words, from, to, veneer, |pc, target| {
                     if wanted(&target) {
                        part.push((pc, target));
                     }
                  });
                  part
               })
            })
            .collect();
         for handle in handles {
            found.extend(handle.join().unwrap_or_default());
         }
      });
   }
   found
}

pub const JUMP_LEN: usize = 16;

#[must_use]
pub fn absolute_jump(to: usize) -> [u8; JUMP_LEN] {
   let mut jump = [0; JUMP_LEN];
   jump[..4].copy_from_slice(&0x5800_0050u32.to_le_bytes());
   jump[4..8].copy_from_slice(&0xD61F_0200u32.to_le_bytes());
   jump[8..].copy_from_slice(&(to as u64).to_le_bytes());
   jump
}

#[must_use]
pub fn pass_x3_stub(detour: usize, slot: usize) -> [u8; 32] {
   let mut stub = [0; 32];
   stub[..4].copy_from_slice(&0x5800_0083u32.to_le_bytes());
   stub[4..8].copy_from_slice(&0xF940_0063u32.to_le_bytes());
   stub[8..12].copy_from_slice(&0x5800_0090u32.to_le_bytes());
   stub[12..16].copy_from_slice(&0xD61F_0200u32.to_le_bytes());
   stub[16..24].copy_from_slice(&(slot as u64).to_le_bytes());
   stub[24..32].copy_from_slice(&(detour as u64).to_le_bytes());
   stub
}

const NOP: u32 = 0xD503_201F;

const fn mov(d: u32, m: u32) -> u32 {
   0xAA00_03E0 | (m << 16) | d
}

#[must_use]
pub fn sret_caller(target: usize) -> Vec<u8> {
   let mut words = vec![
      0xA9BE_7BFD,
      0x9100_03FD,
      0xF900_0BF3,
      mov(19, 0),
      mov(8, 0),
   ];
   words.extend((0..7).map(|reg| mov(reg, reg + 1)));
   words.extend([
      0xF940_13E7,
      NOP,
      0x5800_00D0,
      0xD63F_0200,
      mov(0, 19),
      0xF940_0BF3,
      0xA8C2_7BFD,
      0xD65F_03C0,
   ]);
   let mut code = words
      .iter()
      .flat_map(|word| word.to_le_bytes())
      .collect::<Vec<u8>>();
   code.extend((target as u64).to_le_bytes());
   code
}

#[must_use]
pub fn sret_callee(detour: usize, return_arg: Option<u32>) -> Vec<u8> {
   let mut words = (1..8)
      .rev()
      .map(|reg| mov(reg, reg - 1))
      .collect::<Vec<u32>>();
   words.push(mov(0, 8));
   words.extend(return_arg.map(|arg| mov(arg, 30)));
   let mut code = words
      .iter()
      .flat_map(|word| word.to_le_bytes())
      .collect::<Vec<u8>>();
   code.extend(absolute_jump(detour));
   code
}

#[must_use]
pub fn sret_callee_full(detour: usize) -> Vec<u8> {
   let mut words = vec![
      0xD100_83FF,
      0xA901_7BFD,
      0x9100_43FD,
      0xF900_03E7,
   ];
   words.extend((1..8).rev().map(|reg| mov(reg, reg - 1)));
   words.extend([
      mov(0, 8),
      0x5800_00D0,
      0xD63F_0200,
      0xA941_7BFD,
      0x9100_83FF,
      0xD65F_03C0,
      NOP,
   ]);
   let mut code = words
      .iter()
      .flat_map(|word| word.to_le_bytes())
      .collect::<Vec<u8>>();
   code.extend((detour as u64).to_le_bytes());
   code
}

#[cfg(all(any(target_os = "macos", windows), target_arch = "aarch64"))]
#[repr(C)]
pub struct Regs {
   pub x:   [u64; 9],
   pub ret: u64,
   pub v:   [u128; 8],
}

#[cfg(all(any(target_os = "macos", windows), target_arch = "aarch64"))]
impl Regs {
   #[must_use]
   pub const fn args(&self) -> [u64; 4] {
      [self.x[0], self.x[1], self.x[2], self.x[3]]
   }
}

#[cfg(all(any(target_os = "macos", windows), target_arch = "aarch64"))]
pub type Observer = extern "C" fn(ctx: usize, regs: &Regs);

#[must_use]
pub fn observe_stub(observer: usize, ctx: usize, slot: usize) -> Vec<u8> {
   const FRAME: u32 = 0xD0;
   let pair = |base: u32, scale: u32, first: u32, second: u32, at: u32| {
      base | ((at / scale) & 0x7F) << 15 | second << 10 | 31 << 5 | first
   };
   let pairs = |gpr: u32, simd: u32| {
      let gprs = [(0, 1), (2, 3), (4, 5), (6, 7), (8, 30)]
         .into_iter()
         .zip((0..).step_by(16))
         .map(move |((first, second), at)| pair(gpr, 8, first, second, at));
      let simds = [(0, 1), (2, 3), (4, 5), (6, 7)]
         .into_iter()
         .zip((80..).step_by(32))
         .map(move |((first, second), at)| pair(simd, 16, first, second, at));
      gprs.chain(simds).collect::<Vec<u32>>()
   };
   let literal = |at: usize, pool: usize, index: usize, reg: u32| {
      let words = u32::try_from(pool + index * 2 - at).unwrap_or(0);
      0x5800_0000 | words << 5 | reg
   };
   let mut words = vec![0xD100_03FF | FRAME << 10];
   words.extend(pairs(0xA900_0000, 0xAD00_0000));
   let calls_at = words.len();
   words.extend([0, 0x9100_03E1, 0, 0xD63F_0200]);
   words.extend(pairs(0xA940_0000, 0xAD40_0000));
   words.push(0x9100_03FF | FRAME << 10);
   let jumps_at = words.len();
   words.extend([0, 0xF940_0210, 0xD61F_0200]);
   if words.len() % 2 == 1 {
      words.push(NOP);
   }
   let pool = words.len();
   words[calls_at] = literal(calls_at, pool, 0, 0);
   words[calls_at + 2] = literal(calls_at + 2, pool, 1, 16);
   words[jumps_at] = literal(jumps_at, pool, 2, 16);
   let mut code = words
      .iter()
      .flat_map(|word| word.to_le_bytes())
      .collect::<Vec<u8>>();
   for word in [ctx, observer, slot] {
      code.extend((word as u64).to_le_bytes());
   }
   code
}

#[cfg(all(any(target_os = "macos", windows), target_arch = "aarch64"))]
pub unsafe fn observe(
   image: &Image<'static>,
   addr: usize,
   observer: Observer,
   ctx: usize,
) -> Result<crate::Observed, crate::Error> {
   use std::sync::atomic::AtomicPtr;

   let slot = Box::leak(Box::new(AtomicPtr::new(std::ptr::null_mut())));
   let stub = crate::image::jit_copy(&observe_stub(
      observer as usize,
      ctx,
      std::ptr::from_ref(slot).addr(),
   ))
   .ok_or_else(|| {
      crate::Error::Attach {
         backend: "observe",
         target:  addr,
         message: "no memory for the stub".to_owned(),
      }
   })?;
   let (target, stub) = image.hook_targets(addr, stub)?;
   let hook = unsafe { crate::Inline::attach_into(target, stub, slot) }?;
   Ok(crate::Observed { addr, hook })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn sret_thunks_reach_their_targets() {
      let caller = sret_caller(0x1234_5678_9ABC);
      let ldr = caller
         .as_chunks::<4>()
         .0
         .iter()
         .position(|&word| u32::from_le_bytes(word) == 0x5800_00D0)
         .expect("loads its target");
      assert_eq!(caller.len() % 8, 0);
      assert_eq!(&caller[ldr * 4 + 24..], 0x1234_5678_9ABCu64.to_le_bytes());
      let entry = sret_callee(0x42, None);
      assert_eq!(&entry[entry.len() - 8..], 0x42u64.to_le_bytes());
      assert_eq!(
         u32::from_le_bytes(entry[28..32].try_into().unwrap()),
         mov(0, 8)
      );
      let full = sret_callee_full(0x42);
      let ldr = full
         .as_chunks::<4>()
         .0
         .iter()
         .position(|&word| u32::from_le_bytes(word) == 0x5800_00D0)
         .expect("loads its detour");
      assert_eq!(full.len() % 8, 0);
      assert_eq!(&full[ldr * 4 + 24..], 0x42u64.to_le_bytes());
      assert_eq!(
         u32::from_le_bytes(full[44..48].try_into().unwrap()),
         mov(0, 8)
      );
   }

   #[test]
   fn decodes_writeback_loads() {
      assert_eq!(decode(0x3CCB_8C60, 0), Insn::Writeback {
         rt:   0,
         rn:   3,
         imm:  0xB8,
         load: true,
      });
      assert_eq!(decode(0xB84E_8C68, 0), Insn::Writeback {
         rt:   8,
         rn:   3,
         imm:  0xE8,
         load: true,
      });
   }

   #[test]
   fn decodes_the_forms_locators_match() {
      assert_eq!(decode(0xD65F_03C0, 0), Insn::Ret);
      assert_eq!(decode(0x7100_081F, 0), Insn::CmpImm {
         rn:   0,
         imm:  2,
         wide: false,
      });
      assert_eq!(decode(0xB100_041F, 0), Insn::CmnImm {
         rn:   0,
         imm:  1,
         wide: true,
      });
      assert_eq!(decode(0x3100_091F, 0), Insn::CmnImm {
         rn:   8,
         imm:  2,
         wide: false,
      });
      assert_eq!(decode(0x1A9F_07E0, 0), Insn::Cset {
         rd:   0,
         cond: cond::NE,
      });
      assert_eq!(decode(0x1A9F_17E0, 0), Insn::Cset {
         rd:   0,
         cond: cond::EQ,
      });
      assert_eq!(decode(0x5280_0040, 0), Insn::MovZ {
         rd:   0,
         imm:  2,
         wide: false,
      });
      assert_eq!(decode(0x97FF_F3D6, 0x10000), Insn::Bl {
         target: 0x10000 - 0x30A8,
      });
   }
}
