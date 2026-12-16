use std::collections::BTreeMap;

use crate::{
   Found,
   index::{
      Index,
      Op,
   },
};

const CHAT: &str = "ui/chat_column.rs";
const PAGE: &str = "ui/page.rs";
const PANEL: &str = "ui/side_panel.rs";
const REACH: usize = 16;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct SidePanel {
   pub div_new: usize,
   pub row:     usize,
   pub panel:   usize,
}

pub fn side_panel(ix: &Index<'_>, div_new: usize) -> Found<SidePanel> {
   let rows = divs(ix, CHAT, div_new);
   let [(_, rows)] = &rows[..] else {
      return Err(format!("{} functions build the chat column", rows.len()));
   };
   let [_, row, _, _] = rows[..] else {
      return Err(format!("the chat column has {} parts", rows.len()));
   };
   let panel = divs(ix, PANEL, div_new)
      .into_iter()
      .filter(|(_, parts)| parts.len() >= 3)
      .min_by_key(|(_, parts)| parts[0])
      .map(|(_, parts)| parts[2])
      .ok_or("nothing builds the side panel")?;
   Ok(SidePanel {
      div_new,
      row,
      panel,
   })
}

pub fn page(ix: &Index<'_>, div_new: usize) -> Found<usize> {
   let pages = divs(ix, PAGE, div_new)
      .into_iter()
      .map(|(func, _)| func)
      .collect::<Vec<_>>();
   crate::one("page", &pages)
}

fn divs(ix: &Index<'_>, file: &str, div_new: usize) -> Vec<(usize, Vec<usize>)> {
   let mut found = BTreeMap::<usize, Vec<(u32, usize)>>::new();
   let wanted = ix
      .locations()
      .filter(|location| ix.str_of(location.file).replace('\\', "/").ends_with(file));
   for location in wanted {
      let slot = location.file.slot;
      for (site, _) in ix.loads_of(slot..slot + 1) {
         let Some(func) = ix.function(site) else {
            continue;
         };
         let steps = func.steps();
         let made = steps
            .iter()
            .skip_while(|step| step.at < site)
            .take(REACH)
            .any(|step| step.op == Op::Call(div_new));
         if made {
            found
               .entry(func.start)
               .or_default()
               .push((location.line, slot));
         }
      }
   }
   found
      .into_iter()
      .map(|(func, mut parts)| {
         parts.sort_unstable();
         parts.dedup();
         (func, parts.into_iter().map(|(_, slot)| slot).collect())
      })
      .collect()
}
