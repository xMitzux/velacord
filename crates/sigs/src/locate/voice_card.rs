use iced_x86::{
   Code,
   Decoder,
   DecoderOptions,
   Instruction,
   OpKind,
   Register,
};

use crate::{
   Found,
   index::Index,
};

const NO_STATUS: &[u8] = b"Set a channel status";
const TEXT_AT: i64 = 0x38;
const LOOK_BACK: usize = 32;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct VoiceCard {
   pub status_built: usize,
   pub text_at:      usize,
}

pub fn status(ix: &Index<'_>) -> Found<VoiceCard> {
   let mut found = Vec::new();
   for func in ix.literal(NO_STATUS).iter() {
      let Some(code) = func.end.checked_sub(func.start).and_then(|len| ix.image.read(func.start, len)) else {
         continue;
      };
      let code = Decoder::with_ip(64, code, func.start as u64, DecoderOptions::NONE)
         .into_iter()
         .collect::<Vec<_>>();
      for (at, insn) in code.iter().enumerate() {
         if insn.code() != Code::Call_rel32_64 {
            continue;
         }
         let Some(args) = args_base(&code[at.saturating_sub(3)..at]) else {
            continue;
         };
         let stored = code[at.saturating_sub(LOOK_BACK)..at]
            .iter()
            .any(|store| stores_text(store, args));
         if stored {
            found.push(insn.ip() as usize);
         }
      }
   }
   found.sort_unstable();
   found.dedup();
   match found[..] {
      [status_built] => {
         Ok(VoiceCard {
            status_built,
            text_at: TEXT_AT as usize,
         })
      },
      _ => Err(format!("{} voice card status builders", found.len())),
   }
}

fn args_base(before: &[Instruction]) -> Option<(Register, i64)> {
   before.iter().rev().find_map(|insn| {
      (insn.code() == Code::Lea_r64_m && insn.op0_register() == Register::RCX && insn.memory_index() == Register::None)
         .then(|| (insn.memory_base(), insn.memory_displacement64() as i64))
   })
}

fn stores_text(insn: &Instruction, (base, at): (Register, i64)) -> bool {
   matches!(insn.code(), Code::Movups_xmmm128_xmm | Code::Movdqu_xmmm128_xmm | Code::Movaps_xmmm128_xmm)
      && insn.op0_kind() == OpKind::Memory
      && insn.memory_base() == base
      && insn.memory_displacement64() as i64 == at + TEXT_AT
}
