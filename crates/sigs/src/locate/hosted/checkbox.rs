use crate::{
   Found,
   index::{
      CodeMap,
      flow::Val,
   },
   locate::{
      gpui_layout::where_handler_goes,
      hosted::{
         Call,
         Page,
         fits,
      },
      parts::Element,
   },
   pick::Pick,
};

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Checkbox {
   pub element: Element,
   pub shown:   usize,
   pub changed: usize,
}

pub fn checkbox(ix: &CodeMap<'_>) -> Found<Option<Checkbox>> {
   const ANCHORS: [&str; 3] = [
      "leave-group-dm-silently",
      "suppressed-dont-show-again",
      "ptt-permission-dont-show-again",
   ];
   let (mut misses, mut inlined) = (Vec::new(), false);
   for anchor in ANCHORS {
      match made_on(ix, anchor.as_bytes()) {
         Ok(None) => inlined = true,
         Ok(found) => return Ok(found),
         Err(err) => misses.push(format!("{anchor}: {err}")),
      }
   }
   if inlined {
      Ok(None)
   } else {
      Err(misses.join("; "))
   }
}

fn made_on(ix: &CodeMap<'_>, anchor: &[u8]) -> Found<Option<Checkbox>> {
   let Some(page) = Page::anchored(ix, anchor)? else {
      return Ok(None);
   };
   let (new, setters) = page.calls[page.builder("a Checkbox")?..]
      .split_first()
      .ok_or("a page without calls makes no Checkbox")?;
   let Val::Stack(built) = new.slot else {
      return Err("Checkbox::new hands back nothing in the frame".to_owned());
   };
   let mut handlers = setters.iter();
   let (set, (changed, bytes)) = handlers
      .find_map(|call| Some((call, where_handler_goes(ix, call.callee)?)))
      .ok_or("nothing looks like Checkbox::on_change")?;
   fits("Checkbox", bytes, &[changed + 16])?;

   let between = page.body.lines().take(set.at).skip(new.at);
   let flags = between.filter_map(|line| {
      let (value, place) = line.op().store().filter(|(_, place)| place.size == 1)?;
      let field = usize::try_from(line.on_stack(place)? - built).ok()?;
      (line.number(value) == Some(1) && field < bytes).then_some(field)
   });
   let shown = flags.single("a flag of the Checkbox ahead of on_change")?;

   let mut wrappers = handlers.filter(|call| set.slot != Val::Unknown && call.args[1] == set.slot);
   let into_any = wrappers.find_map(|call| {
      let inner = Call::all_in(&ix.func(call.callee).ok()?.flat_body(), 0);
      let into_any = inner[Call::first_located(ix, &inner).ok()?].callee;
      mentions_checkbox(ix, into_any).then_some(into_any)
   });
   let element = Element {
      make: new.callee,
      finish: into_any.ok_or("no div.child ends in the into_any_element of the Checkbox")?,
      bytes,
   };
   Ok(Some(Checkbox {
      element,
      shown,
      changed,
   }))
}

fn mentions_checkbox(ix: &CodeMap<'_>, func: usize) -> bool {
   const NAMES: [&[u8]; 2] = [b"leyline::hosted::Checkbox", b"mana_html::hosted::Checkbox"];
   let Ok(func) = ix.func(func) else {
      return false;
   };
   let body = func.flat_body();
   let addresses = body.steps.iter().filter_map(|step| step.op.address());
   let numbers = body.lines().flat_map(|line| {
      let words = line.op().stores();
      words.filter_map(move |(value, _)| line.number(value))
   });
   NAMES.iter().any(|name| {
      let mut texts = addresses
         .clone()
         .filter_map(|(_, at)| ix.image.read(at, name.len()));
      texts.any(|text| text == *name) && numbers.clone().any(|number| number == name.len() as u64)
   })
}
