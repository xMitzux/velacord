use iced_x86::{
   Decoder,
   DecoderOptions,
   Instruction,
   Mnemonic,
   OpKind,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Isa,
   },
   locate::PatchOfCode,
};

const LOG: &[u8] = b"another build is already installed";
const REACH: u64 = 0x200;

pub fn only_newer(ix: &CodeMap<'_>) -> Found<PatchOfCode> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("the installed build check is only known on x86-64".to_owned());
   }
   let mut sites = Vec::new();
   for func in ix.literal(LOG).iter() {
      let code = ix
         .image
         .read(func.start, func.size())
         .ok_or_else(|| format!("there's no code at {:#x}", func.start))?;
      let insns = Decoder::with_ip(64, code, func.start as u64, DecoderOptions::NONE)
         .into_iter()
         .collect::<Vec<_>>();
      let logs = insns
         .iter()
         .filter(|insn| insn.mnemonic() == Mnemonic::Lea && insn.is_ip_rel_memory_operand())
         .filter(|insn| {
            usize::try_from(insn.ip_rel_memory_address())
               .ok()
               .and_then(|target| ix.image.read(target, LOG.len() + 0x20))
               .is_some_and(|text| text.windows(LOG.len()).any(|part| part == LOG))
         })
         .map(Instruction::ip)
         .collect::<Vec<_>>();
      let checks = insns
         .windows(6)
         .filter_map(|six| version_check(six).map(|target| (target, six[5].ip())))
         .collect::<Vec<_>>();
      sites.extend(logs.iter().filter_map(|&log| {
         checks
            .iter()
            .filter(|&&(target, _)| target < log && log - target < REACH)
            .max()
            .map(|&(_, site)| site)
      }));
   }
   crate::distinct(&mut sites);
   let site = usize::try_from(crate::one("installed build check", &sites)?)
      .map_err(|err| err.to_string())?;
   match ix.image.read(site, 2) {
      Some([0x0F, 0x85]) => PatchOfCode::at(ix, site + 1, &[0x87]),
      Some([0x75, _]) => PatchOfCode::at(ix, site, &[0x77]),
      _ => Err(format!("the installed build check at {site:#x} is no jne")),
   }
}

fn version_check(six: &[Instruction]) -> Option<u64> {
   let target = six[1].near_branch_target();
   let same = six.chunks_exact(2).all(|pair| {
      pair[0].mnemonic() == Mnemonic::Cmp
         && pair[0].op0_kind() == OpKind::Register
         && pair[0].op0_register().is_gpr32()
         && pair[0].op1_kind() == OpKind::Register
         && pair[1].mnemonic() == Mnemonic::Jne
         && pair[1].near_branch_target() == target
   });
   (same && target > six[5].ip()).then_some(target)
}
