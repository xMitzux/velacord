use iced_x86::{
   Code,
   Instruction,
   Mnemonic,
   OpKind,
   Register,
};

use super::ENFORCED;
use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Op,
      Reg,
      Step,
   },
};

const RAX: Reg = 0;

fn behind_opening<'s>(ix: &CodeMap<'_>, head: &'s [Step]) -> &'s [Step] {
   let body = ix.behind_frame(head);
   if body.len() == head.len() {
      body.get(1..).unwrap_or_default()
   } else {
      body
   }
}

pub(super) fn enforced<'ix>(ix: &'ix CodeMap<'ix>) -> Found<Func<'ix>> {
   const OPENING: usize = 3;
   const LONGEST: usize = 11;
   let this = ix.isa.takes(0)?;
   let heads = ix.heads(OPENING, |head| {
      let first = behind_opening(ix, head).first();
      first.is_some_and(|step| {
         matches!(step.op, Op::Imm { reg: RAX, .. }) || loads_client(step, this)
      })
   });
   let reads = heads.filter(|func| {
      let head = func.head(LONGEST);
      reads_flag(ix, behind_opening(ix, &head), this)
   });
   reads.one(ENFORCED)
}

fn loads_client(step: &Step, this: Reg) -> bool {
   let load = step.op.loads_word();
   load.is_some_and(|(reg, from)| (reg, from.base, from.disp) == (this, this, 0))
}

fn reads_flag(ix: &CodeMap<'_>, body: &[Step], this: Reg) -> bool {
   let is = |step: &Step, wanted: &dyn Fn(&Instruction) -> bool| {
      ix.x86(step).is_some_and(|insn| wanted(&insn))
   };
   let adds_client = |insn: &Instruction| {
      insn.code() == Code::Add_r64_rm64
         && insn.op0_register() == Register::RAX
         && insn.memory_base().number() == usize::from(this)
         && insn.memory_index() == Register::None
         && insn.memory_displacement64() == 0
   };
   let answer = match body {
      [state, add, pass, answer @ ..]
         if matches!(state.op, Op::Imm { reg: RAX, .. })
            && is(add, &adds_client)
            && pass.op
               == Op::Move {
                  dst: this,
                  src: RAX,
               } =>
      {
         answer
      },
      [load, add, answer @ ..]
         if loads_client(load, this)
            && matches!(add.op, Op::Offset { reg, base, disp: 1.. } if [reg, base] == [this; 2]) =>
      {
         answer
      },
      _ => return false,
   };
   let [call, flag, negate, _, ret] = answer else {
      return false;
   };
   let negates = |insn: &Instruction| {
      let flips = (insn.op1_kind() == OpKind::Immediate8).then(|| insn.immediate8());
      (insn.mnemonic(), insn.op0_register(), flips) == (Mnemonic::Xor, Register::AL, Some(1))
   };
   call.op.callee().is_some()
      && matches!(flag.op, Op::Load {
         reg: RAX,
         base: RAX,
         size: 1,
         ..
      })
      && ret.op == Op::Ret
      && is(negate, &negates)
}
