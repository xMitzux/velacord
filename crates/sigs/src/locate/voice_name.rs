use crate::{
   Found,
   index::Index,
};

const NAME_LEAF: &[u8] = b"voice-user-name-leaf";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct VoiceName {
   pub row:        usize,
   pub name_color: usize,
   pub text_color: usize,
}

pub fn voice_name(ix: &Index<'_>) -> Found<VoiceName> {
   let mut found = Vec::new();
   for hit in ix.text(NAME_LEAF) {
      for (site, _) in ix.loads_of(hit..hit + 1) {
         let Some(row) = ix.function(site) else {
            continue;
         };
         let Some((_, callee)) = row.calls_at().into_iter().filter(|&(at, _)| at < site).last() else {
            continue;
         };
         let Ok(name_color) = ix.func(callee) else {
            continue;
         };
         let calls = name_color.calls();
         if calls.len() == 3 && calls[0] == calls[1] && calls[2] != calls[0] {
            found.push(VoiceName {
               row:        row.start,
               name_color: name_color.start,
               text_color: calls[0],
            });
         }
      }
   }
   crate::only(found, "voice user name color")
}
