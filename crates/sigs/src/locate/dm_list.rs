use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      passes,
   },
   pick::Pick,
};

const SOURCE: &str = "sidebar/dms.rs";
const LOOKUP_LIMIT: usize = 0x200;
const CHANNELS_READERS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DmList {
   pub row:      usize,
   pub lookup:   usize,
   pub channels: usize,
}

pub fn dm_list(ix: &CodeMap<'_>) -> Found<DmList> {
   let drawn = ix.source(SOURCE);
   if drawn.is_empty() {
      return Err(format!("nothing is built in {SOURCE}"));
   }
   let found = drawn.iter().flat_map(|row| {
      let calls = row.calls().into_iter();
      let calls = calls.filter(|&callee| !drawn.starts_with(callee)).settled();
      let is_reader = |channels: &usize| {
         let func = ix.func(*channels);
         func.is_ok_and(|func| func.callers().len() <= CHANNELS_READERS)
      };
      let channels_of = |&lookup: &usize| {
         let func = ix.func(lookup).ok()?;
         if func.size() > LOOKUP_LIMIT || func.callers().len() != 1 {
            return None;
         }
         let inner = func
            .calls()
            .into_iter()
            .filter(|inner| calls.contains(inner));
         let channels = inner.filter(is_reader).settled().into_iter().lone()?;
         passes_index(ix, row, lookup).then_some((row.start, lookup, channels))
      };
      calls.iter().filter_map(channels_of).collect::<Vec<_>>()
   });
   let (row, lookup, channels) = found.agreed("the DM list's row and its channel lookup")?;
   crate::locate::check_entry_for_hook(ix, row)?;
   Ok(DmList {
      row,
      lookup,
      channels,
   })
}

fn passes_index(ix: &CodeMap<'_>, row: &Func<'_>, lookup: usize) -> bool {
   let [_, _, wanted] = ix.isa.first_args();
   let index = ix.isa.slot_arg(2);
   index.is_some_and(|index| passes(ix.isa, &row.plain_steps(), index, lookup, wanted))
}
