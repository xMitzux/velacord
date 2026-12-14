use iced_x86::{
   Code,
   Decoder,
   DecoderOptions,
   Register,
};

use crate::{
   Found,
   index::Index,
};

const VOICE_PANEL: &[u8] = b"voice-panel";
const LOOK_BACK: usize = 10;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct VoiceSlot {
   pub slot: usize,
}

pub fn voice_slot(ix: &Index<'_>, render: usize) -> Found<VoiceSlot> {
   let mut found = Vec::new();
   for func in ix.literal(VOICE_PANEL).iter().filter(|func| func.start == render) {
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
         let named = code[at.saturating_sub(LOOK_BACK)..at].iter().any(|prev| {
            prev.code() == Code::Lea_r64_m
               && prev.op0_register() == Register::RDX
               && prev.is_ip_rel_memory_operand()
               && ix
                  .image
                  .read(prev.ip_rel_memory_address() as usize, VOICE_PANEL.len())
                  .is_some_and(|text| text == VOICE_PANEL)
         });
         if named {
            found.push(insn.ip() as usize);
         }
      }
   }
   found.sort_unstable();
   found.dedup();
   match found[..] {
      [slot] => Ok(VoiceSlot { slot }),
      _ => Err(format!("{} voice panel slots", found.len())),
   }
}
