use iced_x86::{
   Code,
   Decoder,
   DecoderOptions,
   Register,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Isa,
   },
};

const COPY_ROLE_ID: &[u8] = b"Copy Role ID";
const AFTER: usize = 48;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct RoleMenu {
   pub opened: usize,
}

const fn sets_float(code: Code) -> bool {
   matches!(
      code,
      Code::Movaps_xmm_xmmm128 | Code::Movss_xmm_xmmm32 | Code::Movd_xmm_rm32
   )
}

pub fn role_menu(ix: &CodeMap<'_>) -> Found<RoleMenu> {
   let position = match ix.isa {
      Isa::X86_64 { win64: false } => [Register::XMM0, Register::XMM1],
      _ => [Register::XMM2, Register::XMM3],
   };
   let mut found = Vec::new();
   for builder in ix.literal(COPY_ROLE_ID).iter() {
      for site in ix.call_sites(builder.start) {
         let Some(caller) = ix.function(site) else {
            continue;
         };
         let Some(code) = caller
            .end
            .checked_sub(site)
            .and_then(|len| ix.image.read(site, len))
         else {
            continue;
         };
         let code = Decoder::with_ip(64, code, site as u64, DecoderOptions::NONE)
            .into_iter()
            .take(AFTER)
            .collect::<Vec<_>>();
         let opened = code.iter().enumerate().skip(1).find_map(|(at, insn)| {
            let slot = insn.code() == Code::Call_rm64 && insn.is_ip_rel_memory_operand();
            if insn.code() != Code::Call_rel32_64 && !slot {
               return None;
            }
            let before = &code[at.saturating_sub(4)..at];
            let placed = position.iter().all(|&reg| {
               before
                  .iter()
                  .any(|prev| sets_float(prev.code()) && prev.op0_register() == reg)
            });
            placed.then(|| insn.ip() as usize)
         });
         found.extend(opened);
      }
   }
   crate::distinct(&mut found);
   match found[..] {
      [opened] => Ok(RoleMenu { opened }),
      _ => Err(format!("{} role menus", found.len())),
   }
}
