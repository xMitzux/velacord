use iced_x86::{
   Code,
   Decoder,
   DecoderOptions,
   Instruction,
   Mnemonic,
   OpKind,
   Register,
};
use phoenix_hook::image::Format;

use crate::{
   Found,
   index::{
      CodeMap,
      Isa,
   },
   one,
};

const READ_FAILED: &[u8] = b"X11: Failed to read from clipboard (clipboard)";
const WRITE_FAILED: &[u8] = b"X11: Failed to write to clipboard (clipboard)";
const WORD: usize = 8;
const VTABLE_SIZE: usize = WORD;
const VTABLE_ALIGN: usize = 2 * WORD;
const VTABLE_METHODS: usize = 3 * WORD;
const MOST_PLATFORM_BYTES: usize = 0x1_0000;
const MOST_VTABLE_BYTES: usize = 0x1000;
const WRAPPER_BYTES: std::ops::RangeInclusive<usize> = 0x18..=0x40;
const SMALL_CALLEE_BYTES: usize = 0x100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Clipboard {
   pub read:          usize,
   pub write:         usize,
   pub new_string:    usize,
   pub drop_entries:  usize,
   pub vtable:        usize,
   pub app_platform:  usize,
   pub shared_borrow: usize,
   pub client:        usize,
   pub client_borrow: usize,
   pub entry_stride:  usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Wrapper {
   start: usize,
   field: usize,
   slot:  usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Borrows {
   shared: usize,
   client: usize,
   inner:  usize,
}

fn decode(code: &[u8], start: usize) -> Vec<Instruction> {
   let mut decoder = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE);
   let mut out = Vec::new();
   while decoder.can_decode() {
      let insn = decoder.decode();
      if insn.is_invalid() {
         break;
      }
      out.push(insn);
   }
   out
}

fn field(insn: &Instruction, operand: u32) -> Option<(Register, usize)> {
   (insn.op_kind(operand) == OpKind::Memory
      && insn.memory_base().is_gpr64()
      && insn.memory_index() == Register::None)
      .then(|| {
         usize::try_from(insn.memory_displacement64().cast_signed())
            .ok()
            .map(|at| (insn.memory_base(), at))
      })
      .flatten()
}

fn load(insn: &Instruction) -> Option<(Register, Register, usize)> {
   let (base, at) = (insn.code() == Code::Mov_r64_rm64)
      .then(|| field(insn, 1))
      .flatten()?;
   Some((insn.op0_register(), base, at))
}

fn stored_immediate(insn: &Instruction) -> Option<(Register, usize, i64)> {
   if insn.code() != Code::Mov_rm64_imm32 {
      return None;
   }
   let (base, at) = field(insn, 0)?;
   Some((base, at, insn.immediate(1).cast_signed()))
}

fn wrapper(code: &[u8], start: usize) -> Option<Wrapper> {
   let insns = decode(code, start);
   let end = insns
      .iter()
      .position(|insn| insn.mnemonic() == Mnemonic::Jmp)?;
   let (vtable, slot) = (insns[end].code() == Code::Jmp_rm64)
      .then(|| field(&insns[end], 0))
      .flatten()?;
   let body = &insns[..end];
   let (data, owner, at) = load(body.first()?)?;
   let (table, again, next) = load(body.get(1)?)?;
   let (_, aligned, align) = load(body.get(2)?)?;
   let rounds = body.iter().any(|insn| {
      insn.mnemonic() == Mnemonic::And
         && insn.op1_kind() == OpKind::Immediate8to64
         && insn.immediate(1).cast_signed() == -16
   });
   (owner == Register::RSI
      && again == owner
      && data != owner
      && next == at + WORD
      && table == vtable
      && aligned == table
      && align == VTABLE_ALIGN
      && rounds
      && body[3..].iter().all(|insn| {
         matches!(
            insn.mnemonic(),
            Mnemonic::Dec | Mnemonic::And | Mnemonic::Add | Mnemonic::Lea | Mnemonic::Mov
         ) && !(0..insn.op_count()).any(|operand| {
            insn.op_kind(operand) == OpKind::Memory && insn.mnemonic() != Mnemonic::Lea
         })
      }))
   .then_some(Wrapper {
      start,
      field: at,
      slot,
   })
}

fn borrows(code: &[u8], start: usize) -> Found<Borrows> {
   let insns = decode(code, start);
   let shared = insns
      .iter()
      .find_map(|insn| {
         let (base, at) = (insn.code() == Code::Mov_rm64_r64)
            .then(|| field(insn, 0))
            .flatten()?;
         (base == Register::RSI).then_some(at)
      })
      .ok_or("platform borrow count")?;
   let mut found = Vec::new();
   for (index, window) in insns.windows(3).enumerate() {
      let [check, jump, take] = window else {
         continue;
      };
      let Some((owner, inner)) = (check.code() == Code::Cmp_rm64_imm8)
         .then(|| field(check, 0))
         .flatten()
      else {
         continue;
      };
      if check.immediate(1) != 0
         || jump.mnemonic() != Mnemonic::Jne
         || stored_immediate(take) != Some((owner, inner, -1))
      {
         continue;
      }
      found.push((index, owner, inner));
   }
   let &(first, owner, inner) = found.first().ok_or("client borrow flag")?;
   if found
      .iter()
      .any(|&(_, register, at)| (register, at) != (owner, inner))
   {
      return Err("client borrow flag: the display servers differ".to_owned());
   }
   let client = insns[..first]
      .iter()
      .rev()
      .find_map(|insn| load(insn).filter(|&(register, ..)| register == owner))
      .map(|(_, _, at)| at)
      .ok_or("client pointer")?;
   Ok(Borrows {
      shared,
      client,
      inner,
   })
}

fn builds_string(code: &[u8], start: usize) -> Option<usize> {
   let insns = decode(code, start);
   let end = insns
      .iter()
      .position(|insn| insn.mnemonic() == Mnemonic::Ret)?;
   let insns = &insns[..end];
   let stride = insns.windows(2).find_map(|pair| {
      let [size, align] = pair else { return None };
      (size.op0_register() == Register::EDI
         && align.op0_register() == Register::ESI
         && size.code() == Code::Mov_r32_imm32
         && align.code() == Code::Mov_r32_imm32
         && align.immediate(1) == WORD as u64)
         .then(|| usize::try_from(size.immediate(1)).ok())
         .flatten()
   })?;
   let moves_text = insns.windows(2).any(|pair| {
      pair[0].code() == Code::Movups_xmm_xmmm128
         && pair[1].code() == Code::Movups_xmmm128_xmm
         && field(&pair[0], 1).is_some_and(|(_, at)| at == 0)
         && field(&pair[1], 0) == Some((Register::RAX, 0))
   });
   let stores = insns
      .iter()
      .filter_map(stored_immediate)
      .collect::<Vec<_>>();
   let absent = stores
      .iter()
      .filter(|&&(base, at, value)| base == Register::RAX && at >= 3 * WORD && value == -1)
      .count();
   let item = stores
      .iter()
      .find(|&&(base, at, value)| base != Register::RAX && at == 0 && value == 1)?
      .0;
   let single = stores.contains(&(item, 2 * WORD, 1))
      && insns.iter().any(|insn| {
         insn.code() == Code::Mov_rm64_r64
            && field(insn, 0) == Some((item, WORD))
            && insn.op1_register() == Register::RAX
      });
   (moves_text && absent == 2 && single).then_some(stride)
}

fn drops_entries(code: &[u8], start: usize, stride: usize) -> bool {
   let insns = decode(code, start);
   let Some(end) = insns
      .iter()
      .position(|insn| insn.mnemonic() == Mnemonic::Ret)
   else {
      return false;
   };
   let insns = &insns[..end];
   let loads = insns
      .iter()
      .filter_map(load)
      .filter(|&(_, base, _)| base == Register::RDI)
      .map(|(_, _, at)| at)
      .collect::<Vec<_>>();
   let strides = insns
      .iter()
      .filter(|insn| {
         insn.mnemonic() == Mnemonic::Add
            && insn.op0_register().is_gpr64()
            && insn.op1_kind() != OpKind::Register
            && insn.op1_kind() != OpKind::Memory
            && insn.immediate(1) == stride as u64
      })
      .count();
   let calls = insns
      .iter()
      .filter(|insn| insn.mnemonic() == Mnemonic::Call)
      .count();
   loads == [2 * WORD, WORD] && strides == 1 && calls == 1
}

fn heads_platform(ix: &CodeMap<'_>, vtable: usize) -> bool {
   let image = ix.image;
   let (Some(drop), Some(size), Some(align)) = (
      image.read_usize(vtable),
      image.read_usize(vtable + VTABLE_SIZE),
      image.read_usize(vtable + VTABLE_ALIGN),
   ) else {
      return false;
   };
   (drop == 0 || image.is_function(drop))
      && (WORD..=MOST_PLATFORM_BYTES).contains(&size)
      && matches!(align, 8 | 16)
      && size.is_multiple_of(align)
}

pub fn clipboard(ix: &CodeMap<'_>) -> Found<Clipboard> {
   if ix.image.format != Format::Elf || !matches!(ix.isa, Isa::X86_64 { win64: false }) {
      return Err("requires Linux x86-64".to_owned());
   }
   let read = ix
      .literal(READ_FAILED)
      .one("platform read_from_clipboard")?;
   let write = ix
      .literal(WRITE_FAILED)
      .one("platform write_to_clipboard")?;
   let slots = ix
      .image
      .pointers_to(read.start)
      .into_iter()
      .filter(|at| ix.image.read_usize(at + WORD) == Some(write.start))
      .collect::<Vec<_>>();
   let slot = one("platform clipboard slots", &slots)?;

   let wrappers = ix
      .image
      .functions()
      .into_iter()
      .filter(|(start, end)| WRAPPER_BYTES.contains(&end.saturating_sub(*start)))
      .filter_map(|(start, end)| wrapper(ix.image.read(start, end - start)?, start))
      .filter(|found| (VTABLE_METHODS..MOST_VTABLE_BYTES).contains(&found.slot))
      .collect::<Vec<_>>();
   let pairs = wrappers
      .iter()
      .filter(|found| heads_platform(ix, slot - found.slot))
      .flat_map(|found| {
         wrappers
            .iter()
            .filter(|other| other.slot == found.slot + WORD && other.field == found.field)
            .map(|other| (*found, *other))
      })
      .collect::<Vec<_>>();
   let (app_read, app_write) = one("App clipboard calls", &pairs)?;

   let code = |start: usize| {
      let func = ix.func(start).ok()?;
      ix.image.read(func.start, func.size())
   };
   let mut built = ix
      .func(app_write.start)?
      .callers()
      .iter()
      .flat_map(|caller| caller.calls())
      .collect::<Vec<_>>();
   crate::distinct(&mut built);
   let built = built
      .into_iter()
      .filter_map(|callee| {
         let code = code(callee).filter(|code| code.len() <= SMALL_CALLEE_BYTES)?;
         Some((callee, builds_string(code, callee)?))
      })
      .collect::<Vec<_>>();
   let (new_string, entry_stride) = one("ClipboardItem::new_string", &built)?;

   let mut dropped = write.calls();
   crate::distinct(&mut dropped);
   dropped.retain(|&callee| {
      code(callee).is_some_and(|code| {
         code.len() <= SMALL_CALLEE_BYTES && drops_entries(code, callee, entry_stride)
      })
   });
   let drop_entries = one("ClipboardItem entries drop", &dropped)?;

   let of = |start: usize| code(start).ok_or("platform clipboard code");
   let borrowed = borrows(of(read.start)?, read.start)?;
   if borrows(of(write.start)?, write.start)? != borrowed {
      return Err("platform clipboard: read and write borrow differently".to_owned());
   }
   Ok(Clipboard {
      read: app_read.start,
      write: app_write.start,
      new_string,
      drop_entries,
      vtable: slot - app_read.slot,
      app_platform: app_read.field,
      shared_borrow: borrowed.shared,
      client: borrowed.client,
      client_borrow: borrowed.inner,
      entry_stride,
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   const APP_READ: &[u8] = &[
      0x48, 0x8b, 0x86, 0x00, 0x03, 0x00, 0x00, 0x48, 0x8b, 0x8e, 0x08, 0x03, 0x00, 0x00, 0x48,
      0x8b, 0x51, 0x10, 0x48, 0xff, 0xca, 0x48, 0x83, 0xe2, 0xf0, 0x48, 0x8d, 0x34, 0x10, 0x48,
      0x83, 0xc6, 0x10, 0xff, 0xa1, 0x38, 0x02, 0x00, 0x00,
   ];
   const APP_WRITE: &[u8] = &[
      0x48, 0x8b, 0x86, 0x00, 0x03, 0x00, 0x00, 0x48, 0x8b, 0x8e, 0x08, 0x03, 0x00, 0x00, 0x48,
      0x8b, 0x71, 0x10, 0x48, 0xff, 0xce, 0x48, 0x83, 0xe6, 0xf0, 0x48, 0x01, 0xc6, 0x48, 0x83,
      0xc6, 0x10, 0xff, 0xa1, 0x40, 0x02, 0x00, 0x00,
   ];
   const OTHER_JUMP: &[u8] = &[
      0x48, 0x8b, 0x87, 0xd0, 0x37, 0x00, 0x00, 0x48, 0x8b, 0x8f, 0xd8, 0x37, 0x00, 0x00, 0x48,
      0x89, 0xc7, 0xff, 0xa1, 0x38, 0x02, 0x00, 0x00,
   ];
   const NEW_STRING: &[u8] = &[
      0x41, 0x56, 0x53, 0x50, 0x48, 0x89, 0xf3, 0x49, 0x89, 0xfe, 0xff, 0x15, 0x60, 0x06, 0xce,
      0x04, 0xbf, 0x48, 0x00, 0x00, 0x00, 0xbe, 0x08, 0x00, 0x00, 0x00, 0xff, 0x15, 0xb8, 0x04,
      0xce, 0x04, 0x48, 0x85, 0xc0, 0x74, 0x3c, 0x48, 0x8b, 0x4b, 0x10, 0x48, 0x89, 0x48, 0x10,
      0x0f, 0x10, 0x03, 0x0f, 0x11, 0x00, 0x48, 0xc7, 0x40, 0x18, 0xff, 0xff, 0xff, 0xff, 0x48,
      0xc7, 0x40, 0x30, 0xff, 0xff, 0xff, 0xff, 0x49, 0xc7, 0x06, 0x01, 0x00, 0x00, 0x00, 0x49,
      0x89, 0x46, 0x08, 0x49, 0xc7, 0x46, 0x10, 0x01, 0x00, 0x00, 0x00, 0x4c, 0x89, 0xf0, 0x48,
      0x83, 0xc4, 0x08, 0x5b, 0x41, 0x5e, 0xc3,
   ];
   const DROP_ENTRIES: &[u8] = &[
      0x41, 0x57, 0x41, 0x56, 0x53, 0x48, 0x8b, 0x47, 0x10, 0x48, 0x85, 0xc0, 0x74, 0x27, 0x48,
      0x8b, 0x5f, 0x08, 0x41, 0xbf, 0x01, 0x00, 0x00, 0x00, 0x49, 0x29, 0xc7, 0x0f, 0x1f, 0x44,
      0x00, 0x00, 0x48, 0x89, 0xdf, 0xe8, 0x18, 0xfa, 0xde, 0xff, 0x48, 0x83, 0xc3, 0x48, 0x49,
      0xff, 0xc7, 0x49, 0x83, 0xff, 0x01, 0x75, 0xeb, 0x5b, 0x41, 0x5e, 0x41, 0x5f, 0xc3,
   ];
   const READ_HEAD: &[u8] = &[
      0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x53, 0x48, 0x81, 0xec, 0x88, 0x01,
      0x00, 0x00, 0x49, 0xbc, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x48, 0x8b, 0x46,
      0x50, 0x49, 0x8d, 0x4c, 0x24, 0xff, 0x48, 0x39, 0xc8, 0x0f, 0x83, 0xd0, 0x14, 0x00, 0x00,
      0x48, 0x89, 0xf3, 0x49, 0x89, 0xff, 0x48, 0xff, 0xc0, 0x48, 0x89, 0x46, 0x50, 0x48, 0x8b,
      0x46, 0x58, 0x48, 0x85, 0xc0, 0x74, 0x4d, 0x4c, 0x8b, 0x73, 0x60, 0x83, 0xf8, 0x01, 0x75,
      0x50, 0x49, 0x83, 0x7e, 0x10, 0x00, 0x0f, 0x85, 0xb3, 0x14, 0x00, 0x00, 0x49, 0xc7, 0x46,
      0x10, 0xff, 0xff, 0xff, 0xff, 0x49, 0x83, 0xbe, 0x10, 0x02, 0x00, 0x00, 0xff, 0x0f, 0x84,
      0x6c, 0x14, 0x00, 0x00, 0x49, 0x8d, 0xb6, 0xf8, 0x01, 0x00, 0x00, 0x49, 0x83, 0xbe, 0xf8,
      0x01, 0x00, 0x00, 0xff, 0x0f, 0x84, 0x82, 0x01, 0x00, 0x00, 0x4c, 0x89, 0xff, 0xff, 0x15,
      0xb5, 0xd0, 0xd9, 0x06, 0xe9, 0x50, 0x14, 0x00, 0x00, 0x49, 0xc7, 0x07, 0xff, 0xff, 0xff,
      0xff, 0xe9, 0x48, 0x14, 0x00, 0x00, 0x49, 0x83, 0x7e, 0x10, 0x00, 0x0f, 0x85, 0x6c, 0x14,
      0x00, 0x00, 0x49, 0xc7, 0x46, 0x10, 0xff, 0xff, 0xff, 0xff,
   ];

   #[test]
   fn reads_app_wrappers() {
      assert_eq!(
         wrapper(APP_READ, 0x1000),
         Some(Wrapper {
            start: 0x1000,
            field: 0x300,
            slot:  0x238,
         })
      );
      assert_eq!(
         wrapper(APP_WRITE, 0x2000),
         Some(Wrapper {
            start: 0x2000,
            field: 0x300,
            slot:  0x240,
         })
      );
      assert_eq!(wrapper(OTHER_JUMP, 0x3000), None);
      assert_eq!(wrapper(NEW_STRING, 0x4000), None);
   }

   #[test]
   fn reads_item_layout() {
      assert_eq!(builds_string(NEW_STRING, 0x1000), Some(0x48));
      assert_eq!(builds_string(DROP_ENTRIES, 0x1000), None);
      assert!(drops_entries(DROP_ENTRIES, 0x1000, 0x48));
      assert!(!drops_entries(DROP_ENTRIES, 0x1000, 0x40));
      assert!(!drops_entries(NEW_STRING, 0x1000, 0x48));
   }

   #[test]
   fn reads_borrow_flags() {
      assert_eq!(
         borrows(READ_HEAD, 0x1000),
         Ok(Borrows {
            shared: 0x50,
            client: 0x60,
            inner:  0x10,
         })
      );
      assert!(borrows(NEW_STRING, 0x1000).is_err());
   }
}
