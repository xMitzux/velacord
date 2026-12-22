use std::ops::Range;

use iced_x86::{
   Code,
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
      Index,
      Isa,
   },
   one,
};

const ENTRY_STRIDE_SHIFT: u32 = 4;
const HEAD_INSNS: usize = 96;
const JUMP_INSNS: usize = 12;
const CASE_INSNS: usize = 14;
const MOST_CASES: usize = 40;
const SCAN_INSNS: usize = 16;
const BEFORE_INSNS: usize = 8;
const MOST_CALLEE_BYTES: usize = 0x1_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RailEntries {
   pub entries:    isize,
   pub len:        isize,
   pub stride:     usize,
   pub payload:    isize,
   pub guild_tag:  u32,
   pub guilds:     isize,
   pub guilds_len: isize,
   pub guild_id:   isize,
}

pub(super) fn decode(ix: &Index<'_>, start: usize, end: usize, most: usize) -> Vec<Instruction> {
   let Some(code) = ix.image.read(start, end.saturating_sub(start)) else {
      return Vec::new();
   };
   let mut decoder = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE);
   let mut out = Vec::new();
   while decoder.can_decode() && out.len() < most {
      let insn = decoder.decode();
      if insn.is_invalid() {
         break;
      }
      out.push(insn);
   }
   out
}

pub(super) fn memory_at(insn: &Instruction, operand: u32) -> Option<(Register, Register, u32, isize)> {
   (insn.op_kind(operand) == OpKind::Memory).then(|| {
      (
         insn.memory_base(),
         insn.memory_index(),
         insn.memory_index_scale(),
         insn.memory_displacement64() as i64 as isize,
      )
   })
}

fn gpr64(register: Register) -> bool {
   register.is_gpr64()
}

pub(super) struct Head {
   entries:          isize,
   pub(super) len:   isize,
   slot:             Option<(Register, isize)>,
   pub(super) table: usize,
}

pub(super) fn targets(ix: &Index<'_>, table: usize, within: Range<usize>) -> Vec<(u32, usize)> {
   (0..MOST_CASES as u32)
      .map_while(|tag| {
         let raw = ix.image.read(table + 4 * tag as usize, 4)?;
         let delta = i32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
         let target = table.wrapping_add_signed(delta as isize);
         within.contains(&target).then_some((tag, target))
      })
      .collect()
}

pub(super) fn head(ix: &Index<'_>, start: usize, end: usize) -> Found<Head> {
   let insns = decode(ix, start, end, HEAD_INSNS);
   let (at, rail, len) = insns
      .iter()
      .enumerate()
      .find_map(|(at, insn)| {
         if insn.mnemonic() != Mnemonic::Cmp || insn.op_kind(0) != OpKind::Register {
            return None;
         }
         let (base, index, _, offset) = memory_at(insn, 1)?;
         (gpr64(insn.op0_register()) && gpr64(base) && index == Register::None && offset > 0)
            .then_some((at, base, offset))
      })
      .ok_or("the server list entries do not check an index against a length")?;
   let entries = len - 8;
   let loads_entries = insns[at..].iter().any(|insn| {
      insn.mnemonic() == Mnemonic::Mov
         && memory_at(insn, 1).is_some_and(|(base, index, _, offset)| {
            base == rail && index == Register::None && offset == entries
         })
   });
   if !loads_entries {
      return Err(format!("the server list entries are not at rail+{entries:#x}"));
   }
   let shifted = insns[at..].iter().any(|insn| {
      insn.mnemonic() == Mnemonic::Shl
         && insn.op_kind(1) == OpKind::Immediate8
         && insn.immediate8() == ENTRY_STRIDE_SHIFT as u8
   });
   if !shifted {
      return Err("the server list entries are not 16 bytes each".to_owned());
   }
   let slot = insns.windows(2).find_map(|pair| {
      let (load, store) = (&pair[0], &pair[1]);
      let (_, index, _, offset) = memory_at(load, 1)?;
      if load.mnemonic() != Mnemonic::Mov
         || !gpr64(load.op0_register())
         || index != Register::None
         || offset != 4
         || store.mnemonic() != Mnemonic::Mov
         || store.op_kind(1) != OpKind::Register
         || store.op1_register() != load.op0_register()
      {
         return None;
      }
      let (frame, none, _, at) = memory_at(store, 0)?;
      (none == Register::None).then_some((frame, at))
   });
   let table = insns
      .windows(JUMP_INSNS)
      .find_map(|window| {
         let [lea, movsxd, add, rest @ ..] = window else {
            return None;
         };
         let jumps = rest.iter().any(|jump| {
            jump.mnemonic() == Mnemonic::Jmp
               && jump.op_kind(0) == OpKind::Register
               && jump.op0_register() == add.op0_register()
         });
         (lea.mnemonic() == Mnemonic::Lea
            && lea.is_ip_rel_memory_operand()
            && movsxd.mnemonic() == Mnemonic::Movsxd
            && memory_at(movsxd, 1).is_some_and(|(base, _, scale, _)| {
               base == lea.op0_register() && scale == 4
            })
            && add.mnemonic() == Mnemonic::Add
            && jumps)
            .then(|| lea.ip_rel_memory_address() as usize)
      })
      .ok_or("the server list entries are not dispatched through a jump table")?;
   Ok(Head {
      entries,
      len,
      slot,
      table,
   })
}

#[derive(Clone, Copy)]
struct GuildCase {
   tag:        u32,
   payload:    Option<(Register, isize)>,
   guilds_len: isize,
}

fn guild_case(ix: &Index<'_>, tag: u32, target: usize, end: usize) -> Option<GuildCase> {
   let insns = decode(ix, target, end, CASE_INSNS);
   let payload = insns.first().and_then(|insn| {
      let (base, index, _, offset) = memory_at(insn, 1)?;
      (insn.mnemonic() == Mnemonic::Mov && gpr64(insn.op0_register()) && index == Register::None)
         .then_some((base, offset))
   });
   let (len_at, holder, guilds_len) = insns.iter().enumerate().find_map(|(at, insn)| {
      if insn.mnemonic() != Mnemonic::Cmp || insn.op_kind(0) != OpKind::Register {
         return None;
      }
      let (base, index, _, offset) = memory_at(insn, 1)?;
      (index == Register::None && gpr64(base)).then_some((at, base, offset))
   })?;
   if cloned_by_call(ix, &insns, len_at, holder, guilds_len) {
      return Some(GuildCase {
         tag,
         payload,
         guilds_len,
      });
   }
   let rest = &insns[len_at..];
   let vec_at = rest.iter().position(|insn| {
      insn.mnemonic() == Mnemonic::Mov
         && memory_at(insn, 1).is_some_and(|(base, index, _, offset)| {
            base == holder && index == Register::None && offset == guilds_len - 8
         })
   })?;
   let element = rest[vec_at..].iter().position(|insn| {
      insn.mnemonic() == Mnemonic::Mov
         && memory_at(insn, 1).is_some_and(|(base, index, scale, offset)| {
            base == rest[vec_at].op0_register() && index != Register::None && scale == 8 && offset == 0
         })
   })?;
   let counted = rest[vec_at + element..].iter().any(|insn| {
      insn.has_lock_prefix()
         && matches!(insn.code(), Code::Inc_rm64)
         && memory_at(insn, 0).is_some_and(|(base, ..)| base == rest[vec_at + element].op0_register())
   });
   counted.then_some(GuildCase {
      tag,
      payload,
      guilds_len,
   })
}

fn cloned_by_call(
   ix: &Index<'_>,
   insns: &[Instruction],
   len_at: usize,
   holder: Register,
   guilds_len: isize,
) -> bool {
   const CLONE_INSNS: usize = 6;
   let index = insns[len_at].op0_register();
   let scaled = insns[..len_at].iter().rev().find_map(|insn| {
      let (base, at, scale, offset) = memory_at(insn, 1)?;
      (insn.mnemonic() == Mnemonic::Lea
         && base == Register::None
         && at == index
         && scale == 8
         && offset == 0)
         .then(|| insn.op0_register())
   });
   let Some(scaled) = scaled else {
      return false;
   };
   let added = insns[..len_at].iter().any(|insn| {
      insn.mnemonic() == Mnemonic::Add
         && insn.op_kind(0) == OpKind::Register
         && insn.op0_register() == scaled
         && memory_at(insn, 1).is_some_and(|(base, at, _, offset)| {
            base == holder && at == Register::None && offset == guilds_len - 8
         })
   });
   let rest = &insns[len_at..];
   let Some(picked) = rest.iter().position(|insn| {
      insn.mnemonic() == Mnemonic::Cmovb
         && insn.op_kind(1) == OpKind::Register
         && insn.op1_register() == scaled
   }) else {
      return false;
   };
   let clone = rest[picked..]
      .iter()
      .find(|insn| insn.mnemonic() == Mnemonic::Call)
      .and_then(|call| {
         if call.is_ip_rel_memory_operand() {
            ix.image
               .read_usize(usize::try_from(call.ip_rel_memory_address()).ok()?)
         } else {
            usize::try_from(call.near_branch_target()).ok()
         }
      });
   added
      && clone.is_some_and(|clone| {
         decode(ix, clone, clone + 0x40, CLONE_INSNS)
            .iter()
            .any(|insn| {
               insn.has_lock_prefix()
                  && matches!(insn.code(), Code::Inc_rm64)
                  && memory_at(insn, 0)
                     .is_some_and(|(_, at, _, offset)| at == Register::None && offset == 0)
            })
      })
}

fn guild_id_offset(ix: &Index<'_>, item: usize, guilds: isize) -> Found<isize> {
   let mut seen = vec![item];
   let mut frontier = vec![item];
   let mut offsets = Vec::new();
   for _ in 0..2 {
      let mut next = Vec::new();
      for &func in &frontier {
         let Ok(func) = ix.func(func) else { continue };
         for callee in func.calls() {
            if seen.contains(&callee) {
               continue;
            }
            seen.push(callee);
            next.push(callee);
         }
      }
      for &callee in &next {
         let Ok(func) = ix.func(callee) else { continue };
         if func.size() > MOST_CALLEE_BYTES {
            continue;
         }
         let insns = decode(ix, func.start, func.end, usize::MAX);
         for (at, insn) in insns.iter().enumerate() {
            let Some((base, Register::None, _, offset)) = memory_at(insn, 1) else {
               continue;
            };
            if insn.mnemonic() != Mnemonic::Mov || offset != guilds || !gpr64(base) {
               continue;
            }
            let held = insn.op0_register();
            let window = &insns[at + 1..insns.len().min(at + 1 + SCAN_INSNS)];
            let reads_len = |insn: &Instruction, base: Option<Register>| {
               memory_at(insn, 1).is_some_and(|(held, index, _, offset)| {
                  gpr64(held)
                     && base.is_none_or(|base| held == base)
                     && index == Register::None
                     && offset == guilds + 8
               })
            };
            let loads_len = window.iter().any(|insn| reads_len(insn, Some(base)))
               || base != Register::RBP
                  && insns[at.saturating_sub(BEFORE_INSNS)..at].iter().any(|insn| {
                     insn.mnemonic() == Mnemonic::Mov && reads_len(insn, None)
                  });
            if !loads_len {
               continue;
            }
            offsets.extend(window.iter().filter_map(|insn| {
               if insn.mnemonic() != Mnemonic::Cmp || insn.op_kind(1) != OpKind::Register {
                  return None;
               }
               let (guild, index, _, offset) = memory_at(insn, 0)?;
               let element = window.iter().any(|load| {
                  load.mnemonic() == Mnemonic::Mov
                     && load.op0_register() == guild
                     && memory_at(load, 1)
                        .is_some_and(|(list, at, ..)| list == held || at == held)
               });
               (element
                  && index == Register::None
                  && gpr64(insn.op1_register())
                  && offset >= 0x10)
                  .then_some(offset)
            }));
         }
      }
      frontier = next;
   }
   offsets.sort_unstable();
   offsets.dedup();
   one("the server id inside a server", &offsets)
}

pub fn entries(ix: &Index<'_>, item: usize) -> Found<RailEntries> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("server list filters are x86-64 only".to_owned());
   }
   let func = ix.func(item)?;
   let head = head(ix, func.start, func.end)?;
   let cases = targets(ix, head.table, func.start..func.end)
      .into_iter()
      .filter_map(|(tag, target)| guild_case(ix, tag, target, func.end))
      .collect::<Vec<_>>();
   let case = one("the server tile case", &cases)?;
   let payload = match (head.slot, case.payload) {
      (Some((frame, at)), Some((base, offset))) if frame == base && offset >= at => 4 + offset - at,
      _ => return Err("the server tile reads no index from its entry".to_owned()),
   };
   if payload != 8 {
      return Err(format!("the server tile index sits at entry+{payload:#x}, not +0x8"));
   }
   let guilds = case.guilds_len - 8;
   let guild_id = guild_id_offset(ix, item, guilds)?;
   Ok(RailEntries {
      entries: head.entries,
      len: head.len,
      stride: 1 << ENTRY_STRIDE_SHIFT,
      payload,
      guild_tag: case.tag,
      guilds,
      guilds_len: case.guilds_len,
      guild_id,
   })
}
