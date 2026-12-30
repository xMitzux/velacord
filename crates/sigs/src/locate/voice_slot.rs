use iced_x86::{
   Code,
   Decoder,
   DecoderOptions,
   FlowControl,
   Instruction,
   OpKind,
   Register,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Isa,
   },
   locate::PatchOfCode,
};

const VOICE_PANEL: &[u8] = b"voice-panel";
const LOOK_BACK: usize = 10;
const EMPTY: u64 = u64::MAX;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct VoiceSlot {
   pub slot: usize,
   #[serde(default)]
   pub gate: Option<PatchOfCode>,
}

pub fn voice_slot(ix: &CodeMap<'_>, render: usize) -> Found<VoiceSlot> {
   let named_in = match ix.isa {
      Isa::X86_64 { win64: true } => Register::RDX,
      Isa::X86_64 { win64: false } => Register::RSI,
      _ => return Err("voice panel slots are only located on x86".to_owned()),
   };
   let mut found = Vec::new();
   for func in ix
      .literal(VOICE_PANEL)
      .iter()
      .filter(|func| func.start == render)
   {
      let Some(code) = func
         .end
         .checked_sub(func.start)
         .and_then(|len| ix.image.read(func.start, len))
      else {
         continue;
      };
      let code = Decoder::with_ip(64, code, func.start as u64, DecoderOptions::NONE)
         .into_iter()
         .collect::<Vec<_>>();
      for (at, insn) in code.iter().enumerate() {
         let imported = insn.code() == Code::Call_rm64 && insn.is_ip_rel_memory_operand();
         if insn.code() != Code::Call_rel32_64 && !imported {
            continue;
         }
         let before = code[at.saturating_sub(LOOK_BACK)..at]
            .iter()
            .rev()
            .take_while(|prev| {
               !matches!(
                  prev.flow_control(),
                  FlowControl::Call | FlowControl::IndirectCall
               )
            });
         let named = before.into_iter().any(|prev| {
            prev.code() == Code::Lea_r64_m
               && prev.op0_register() == named_in
               && prev.is_ip_rel_memory_operand()
               && ix
                  .image
                  .read(prev.ip_rel_memory_address() as usize, VOICE_PANEL.len())
                  .is_some_and(|text| text == VOICE_PANEL)
         });
         if named {
            found.push((insn.ip() as usize, gate(ix, &code, at)));
         }
      }
   }
   found.sort_unstable_by_key(|&(slot, _)| slot);
   found.dedup_by_key(|&mut (slot, _)| slot);
   match found[..] {
      [(slot, gate)] => Ok(VoiceSlot { slot, gate }),
      _ => Err(format!("{} voice panel slots", found.len())),
   }
}

fn gate(ix: &CodeMap<'_>, code: &[Instruction], call: usize) -> Option<PatchOfCode> {
   let start = call.saturating_sub(LOOK_BACK);
   let (at, skip) = code[start..call]
      .iter()
      .enumerate()
      .rev()
      .find(|(_, insn)| insn.code() == Code::Je_rel8_64)
      .map(|(at, insn)| (start + at, insn))?;
   let tested = code.get(at.checked_sub(1)?)?;
   let past = code
      .iter()
      .find(|insn| insn.ip() == skip.near_branch_target())?;
   let empties = past.code() == Code::Mov_rm64_imm32
      && past.op0_kind() == OpKind::Memory
      && past.immediate(1) == EMPTY;
   if tested.code() != Code::Test_rm64_r64 || !empties || skip.len() != 2 {
      return None;
   }
   PatchOfCode::at(ix, usize::try_from(skip.ip()).ok()?, &[0x90, 0x90]).ok()
}
