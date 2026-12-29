use crate::{
   Found,
   index::{
      CodeMap,
      flow::Val,
   },
   locate::{
      gpui_layout::handler_store,
      hosted::{
         Built,
         Call,
         Chooser,
         Page,
         fits,
      },
      parts::{
         Choice,
         Element,
         ElementId,
         NamedId,
         Tag,
      },
   },
   pick::Pick,
};

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Radio {
   pub id:       NamedId,
   pub id_bytes: usize,
   pub chooser:  Chooser,
}

fn named_id(id: &Built, bytes: usize) -> Found<NamedId> {
   const NAME: usize = 24;
   let tags = id
      .of_size(1)
      .filter_map(|store| Some((store.at, store.value?)));
   let (tag_at, tag) = tags.single("constant tag of an ElementId")?;
   let name = bytes
      .checked_sub(NAME)
      .ok_or("an ElementId has no room for a name")?;
   let written = id.of_size(8).filter(|store| store.value.is_none());
   let keys = written
      .map(|store| store.at)
      .filter(|&key| key.is_multiple_of(8) && key + 8 <= name && !(key..key + 8).contains(&tag_at));
   let key = keys.single("key of an ElementId")?;
   if tag_at >= name || id.stores.iter().all(|store| store.at < name) {
      return Err(format!("no name is written at {name:#x} of an ElementId"));
   }
   let kind = Tag {
      at:    tag_at,
      value: u8::try_from(tag).map_err(|err| err.to_string())?,
   };
   Ok(NamedId {
      id: ElementId { kind, key },
      name,
   })
}

pub fn radio(ix: &CodeMap<'_>) -> Found<Option<Radio>> {
   const OPTION_LEAST: usize = 0x30;
   let Some(page) = Page::anchored(ix, b"report-radio")? else {
      return Ok(None);
   };
   let end = Call::first_located(ix, &page.calls)?;
   let id = page.builder("the radio's ElementId")?;
   let calls = page
      .calls
      .get(id..end)
      .ok_or("the radio's ElementId is made too late")?;
   let (id, calls) = calls
      .split_first()
      .ok_or("the radio's page makes no RadioGroup")?;
   let id = Built::by(ix, id.callee)?;
   let id_bytes = id.extent(8)?;

   let options_in = |call: &Call| Built::by(ix, call.callee)?.empty_vec(8);
   let (new, options) = calls
      .iter()
      .enumerate()
      .find_map(|(at, call)| Some((at, options_in(call).ok()?)))
      .ok_or("RadioGroup::new not found")?;
   let (change, (changed, bytes)) = calls
      .iter()
      .enumerate()
      .rev()
      .find_map(|(at, call)| Some((at, handler_store(ix, call.callee)?)))
      .ok_or("RadioGroup::on_change not found")?;
   let Some([setter, choose]) = calls.get(new + 1..change) else {
      return Err("RadioGroup::new and on_change are not two calls apart".to_owned());
   };
   let make = option_new(ix, setter.callee)?;
   let option = Choice {
      make,
      bytes: Built::by(ix, make)?.extent(8)?,
   };
   if option.bytes < OPTION_LEAST {
      return Err(format!(
         "{make:#x} builds a {:#x}-byte RadioOption",
         option.bytes
      ));
   }
   fits("RadioGroup", bytes, &[options + 24, changed + 16])?;
   Ok(Some(Radio {
      id: named_id(&id, id_bytes)?,
      id_bytes,
      chooser: Chooser {
         element: Element {
            make: calls[new].callee,
            finish: page.calls[end].callee,
            bytes,
         },
         option,
         options,
         choose: choose.callee,
         changed,
      },
   }))
}

fn option_new(ix: &CodeMap<'_>, options: usize) -> Found<usize> {
   const DEPTH: usize = 3;
   let mut level = vec![options];
   for _ in 0..DEPTH {
      let funcs = level.iter().filter_map(|&func| ix.func(func).ok());
      let calls = funcs
         .flat_map(|func| Call::all_in(&func.flat_body(), 0))
         .collect::<Vec<_>>();
      let on_stack = |call: &&Call| matches!(call.args, [Val::Stack(value), Val::Stack(label), ..] if value != label);
      if let Some(option) = calls.iter().find(on_stack) {
         return Ok(option.callee);
      }
      level.clear();
      for call in calls {
         if !level.contains(&call.callee) {
            level.push(call.callee);
         }
      }
   }
   Err(format!("no RadioOption::new under {options:#x}"))
}
