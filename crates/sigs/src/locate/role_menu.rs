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

const COPY_ROLE_ID: &[u8] = b"Copy Role ID";
const AFTER: usize = 48;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct RoleMenu {
   pub opened: usize,
}

pub fn role_menu(ix: &Index<'_>) -> Found<RoleMenu> {
   let mut found = Vec::new();
   for builder in ix.literal(COPY_ROLE_ID).iter() {
      for site in ix.call_sites(builder.start) {
         let Some(caller) = ix.function(site) else {
            continue;
         };
         let Some(code) = caller.end.checked_sub(site).and_then(|len| ix.image.read(site, len)) else {
            continue;
         };
         let code = Decoder::with_ip(64, code, site as u64, DecoderOptions::NONE)
            .into_iter()
            .take(AFTER)
            .collect::<Vec<_>>();
         let opened = code.iter().enumerate().skip(1).find_map(|(at, insn)| {
            if insn.code() != Code::Call_rel32_64 {
               return None;
            }
            let before = &code[at.saturating_sub(4)..at];
            let floats = |reg| {
               before
                  .iter()
                  .any(|prev| prev.code() == Code::Movaps_xmm_xmmm128 && prev.op0_register() == reg)
            };
            (floats(Register::XMM2) && floats(Register::XMM3)).then(|| insn.ip() as usize)
         });
         found.extend(opened);
      }
   }
   found.sort_unstable();
   found.dedup();
   match found[..] {
      [opened] => Ok(RoleMenu { opened }),
      _ => Err(format!("{} role menus", found.len())),
   }
}
