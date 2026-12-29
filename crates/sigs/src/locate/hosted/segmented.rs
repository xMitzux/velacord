use crate::{
   Found,
   index::{
      CodeMap,
      flow::Val,
   },
   locate::{
      gpui_layout::{
         handler_store,
         inline_handler_store,
      },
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
      },
   },
};

pub fn segmented(ix: &CodeMap<'_>) -> Found<Option<Chooser>> {
   let Some(page) = Page::anchored(ix, b"go-live-quality-upsell")? else {
      return Ok(None);
   };
   let end = Call::first_located(ix, &page.calls)?;
   let new = page.builder("a SegmentedControl")?;
   let calls = page
      .calls
      .get(new..end)
      .ok_or("a SegmentedControl is made too late")?;
   let is_option = |call: &Call| matches!(call.args, [Val::Addr(_), _, Val::Addr(_), _]);
   let options = calls.iter().filter(|call| is_option(call));
   let options = options.collect::<Vec<_>>();
   let [first, .., last] = options[..] else {
      return Err(format!("{} SegmentedOptions", options.len()));
   };
   if options.iter().any(|option| option.callee != first.callee) {
      return Err("the SegmentedOptions come from different builders".to_owned());
   }
   let mut setters = calls.iter().filter(|call| call.at > last.at);
   let choose = setters
      .find(|call| call.args[1] == first.args[0])
      .ok_or("SegmentedControl::value not found")?;
   let handler = setters
      .clone()
      .find_map(|call| handler_store(ix, call.callee))
      .or_else(|| setters.find_map(|call| inline_handler_store(ix, call.callee)));
   let (changed, bytes) = handler.ok_or("SegmentedControl::on_change not found")?;
   let options = Built::by(ix, calls[0].callee)?.empty_vec(8)?;
   fits("SegmentedControl", bytes, &[options + 24, changed + 16])?;
   Ok(Some(Chooser {
      element: Element {
         make: calls[0].callee,
         finish: page.calls[end].callee,
         bytes,
      },
      option: Choice {
         make:  first.callee,
         bytes: Built::by(ix, first.callee)?.extent(8)?,
      },
      options,
      choose: choose.callee,
      changed,
   }))
}
