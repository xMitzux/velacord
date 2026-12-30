use crate::{
   Found,
   index::{
      CodeMap,
      flow::Val,
   },
   locate::{
      gpui_layout::where_handler_goes,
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
   const OPTION_MINIMUM: usize = 0x30;
   let Some(page) = Page::anchored(ix, b"report-radio")? else {
      return Ok(None);
   };
   let end = Call::first_located(ix, &page.calls)?;
   let id = page.builder("which ElementId a radio has")?;
   let calls = page
      .calls
      .get(id..end)
      .ok_or("the radio's ElementId is made too late")?;
   let (id, calls) = calls
      .split_first()
      .ok_or("the radio's page makes no RadioGroup")?;
   let id = Built::by(ix, id.callee)?;
   let id_bytes = id.extent(8)?;

   let options_in = |call: &Call| Built::by(ix, call.callee)?.vec_without_items(8);
   let (new, options) = calls
      .iter()
      .enumerate()
      .find_map(|(at, call)| Some((at, options_in(call).ok()?)))
      .ok_or("nothing looks like RadioGroup::new")?;
   let (change, (changed, bytes)) = calls
      .iter()
      .enumerate()
      .rev()
      .find_map(|(at, call)| Some((at, where_handler_goes(ix, call.callee)?)))
      .ok_or("nothing looks like RadioGroup::on_change")?;
   let Some([setter, choose]) = calls.get(new + 1..change) else {
      return Err("RadioGroup::new and on_change are not two calls apart".to_owned());
   };
   let make = makes_option(ix, setter.callee)?;
   let option = Choice {
      make,
      bytes: Built::by(ix, make)?.extent(8)?,
   };
   if option.bytes < OPTION_MINIMUM {
      return Err(format!(
         "{make:#x} makes a RadioOption of {:#x} bytes",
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

fn makes_option(ix: &CodeMap<'_>, options: usize) -> Found<usize> {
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
   Err(format!("{options:#x} never calls RadioOption::new"))
}
