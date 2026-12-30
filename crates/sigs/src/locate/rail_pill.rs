use iced_x86::{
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
      CodeMap,
      Isa,
   },
   one,
};

const NAME: &[u8] = b"{}-pill";
const FIRST_FIELD: u64 = 0x20;
const LAST_FIELD: u64 = 0x100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RailPill {
   pub build: usize,
   pub state: usize,
}

pub fn pill(ix: &CodeMap<'_>) -> Found<RailPill> {
   let Isa::X86_64 { win64 } = ix.isa else {
      return Err("the server list's unread marks are only read on x86-64".to_owned());
   };
   let second = if win64 { Register::RDX } else { Register::RSI };
   let sites = ix
      .text(NAME)
      .into_iter()
      .flat_map(|at| ix.reads_of(at..at + 1))
      .filter_map(|(site, _)| ix.function(site).map(|func| (site, func)))
      .collect::<Vec<_>>();
   let mut tiles = sites
      .iter()
      .map(|(_, func)| func.start)
      .collect::<Vec<usize>>();
   crate::distinct(&mut tiles);
   let mut found = Vec::new();
   for (site, func) in &sites {
      let Some(&(_, build)) = func.calls_near().iter().find(|(at, callee)| {
         at > site
            && ix.func(*callee).is_ok_and(|callee| {
               let callers = callee.callers();
               callers.iter().count() > 1
                  && callers.iter().all(|caller| tiles.contains(&caller.start))
            })
      }) else {
         continue;
      };
      let end = func
         .calls_near()
         .iter()
         .find_map(|&(at, callee)| (at > *site && callee == build).then_some(at));
      if let Some(state) = end.and_then(|end| state(&decode(ix, *site, end), second)) {
         found.push((build, state));
      }
   }
   crate::distinct(&mut found);
   let (build, state) = one("the server list's unread mark", &found)?;
   crate::locate::check_entry_for_hook(ix, build)?;
   Ok(RailPill { build, state })
}

fn decode(ix: &CodeMap<'_>, start: usize, end: usize) -> Vec<Instruction> {
   let Some(code) = ix.image.read(start, end - start) else {
      return Vec::new();
   };
   Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
      .into_iter()
      .collect()
}

fn state(insns: &[Instruction], second: Register) -> Option<usize> {
   let (frame, held) = insns.iter().rev().find_map(|insn| {
      (insn.mnemonic() == Mnemonic::Lea && insn.op0_register() == second)
         .then(|| (insn.memory_base(), insn.memory_displacement64()))
   })?;
   insns
      .iter()
      .filter(|insn| {
         insn.mnemonic() == Mnemonic::Mov
            && insn.op_kind(0) == OpKind::Memory
            && insn.op_kind(1) == OpKind::Register
            && insn.op1_register().size() == 1
            && insn.memory_base() == frame
      })
      .map(|insn| insn.memory_displacement64().wrapping_sub(held))
      .filter(|field| (FIRST_FIELD..LAST_FIELD).contains(field))
      .last()
      .and_then(|field| usize::try_from(field).ok())
}
