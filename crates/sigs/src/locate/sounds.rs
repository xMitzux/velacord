use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Native,
      Step,
   },
   pick::Pick,
};

const FILE: &[u8] = b"\x07sounds/\xC0\x04.mp3\0";

pub fn play(ix: &Index<'_>) -> Found<usize> {
   let notify = ix
      .literal(b"notification sound: playing")
      .one("notification sound")?;
   let beside = notify
      .calls()
      .into_iter()
      .chain(notify.callers().starts())
      .chain([notify.start]);
   let near = beside
      .filter_map(|start| ix.func(start).ok())
      .flat_map(|func| func.calls())
      .settled();
   ix.text_users(FILE)
      .filter(|func| near.binary_search(&func.start).is_ok() && saves_volume(ix, func))
      .one("sound player that keeps its volume")
      .map(|func| func.start)
}

fn saves_volume(ix: &Index<'_>, func: &Func<'_>) -> bool {
   const HEAD: usize = 64;
   let first_use = |saves: &dyn Fn(&Step) -> Option<bool>, steps: Vec<Step>| {
      steps.iter().take(HEAD).find_map(saves) == Some(true)
   };
   match ix.isa {
      Isa::X86_64 { win64 } => {
         let volume = iced_x86::Register::XMM0 + if win64 { 3_u32 } else { 0 };
         let steps = func.head(HEAD);
         let body = steps
            .iter()
            .position(|step| step.op == crate::index::Op::Ret)
            .map_or(&steps[..], |ret| &steps[..ret]);
         first_use(&|step| x86_saves(ix, step, volume), body.to_vec())
      },
      Isa::Aarch64 => first_use(&arm64_saves, func.flat_steps()),
      Isa::Thumb2 => false,
   }
}

fn x86_saves(ix: &Index<'_>, step: &Step, volume: iced_x86::Register) -> Option<bool> {
   use iced_x86::Mnemonic::{
      Movaps,
      Movss,
      Movups,
   };
   let insn = ix.x86(step)?;
   let named = (0..insn.op_count()).find(|&op| insn.op_register(op) == volume)?;
   Some(named > 0 && matches!(insn.mnemonic(), Movaps | Movups | Movss))
}

fn arm64_saves(step: &Step) -> Option<bool> {
   let Native::Arm64(phoenix_hook::arm64::Insn::Other(word)) = step.native else {
      return None;
   };
   let is = |mask: u32, code: u32| word & mask == code;
   let field = |from: u32| word >> from & 0x1F;
   let (rd, rn, rt2, rm) = (field(0) == 0, field(5) == 0, field(10) == 0, field(16) == 0);

   let vector_memory = is(0x0E00_0000, 0x0C00_0000);
   let vector_data = is(0x0E00_0000, 0x0E00_0000);
   let names_v0 = if vector_memory {
      rd || is(0x3800_0000, 0x2800_0000) && rt2
   } else {
      vector_data && (rd || rn || rt2 || rm)
   };
   let fmov = is(0xFFFF_FC00, 0x1E20_4000) && rn && !rd;
   let mov = is(0xBFE0_FC00, 0x0EA0_1C00) && rn && rm && !rd;
   let stores_one = is(0xFFC0_0000, 0xBD00_0000) || is(0xFFE0_0C00, 0xBC00_0000);
   let stores_two = is(0xFC40_0000, 0x2C00_0000) && !is(0x0180_0000, 0);
   names_v0.then_some(fmov || mov || stores_one || stores_two)
}
