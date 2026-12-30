use crate::{
   Found,
   index::{
      CodeMap,
      Op,
      Step,
   },
   locate::{
      hosted::{
         Built,
         Page,
         fits,
      },
      parts::Element,
   },
   pick::Pick,
};

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Progress {
   pub element: Element,
   pub scale:   usize,
   pub value:   usize,
   pub least:   usize,
   pub most:    usize,
}

pub fn progress(ix: &CodeMap<'_>) -> Found<Option<Progress>> {
   const HUNDRED: u64 = 100.0_f32.to_bits() as u64;
   const LARGEST: u64 = 3;
   const NO_TEXT: u64 = 0xFF;
   let Some(page) = Page::anchored(ix, b"native-survey-progress")? else {
      return Ok(None);
   };
   let calls = &page.calls[page.builder("a ProgressBar")?..];
   let new = calls[0].callee;
   let built = Built::by(ix, new)?;
   let most = built
      .with(4, HUNDRED)
      .single("range end of a ProgressBar")?;
   let scale = built.with(1, LARGEST).single("size of a ProgressBar")?;
   let text = built
      .with(1, NO_TEXT)
      .single("value text of a ProgressBar")?;
   let value = most
      .checked_sub(8)
      .ok_or("a ProgressBar opens with its range")?;
   let (indeterminate, animate) = (most + 4, most + 5);
   let bytes = (value..most).chain([indeterminate, animate]);
   let bytes = bytes.map(|at| built.byte(at)).collect::<Vec<_>>();
   if bytes[..9] != [Some(0); 9] || bytes[9] != Some(1) {
      return Err(format!(
         "ProgressBar::new sets other values around {most:#x}"
      ));
   }

   let looks_at_text = |step: &Step| {
      let read = step.op.load().filter(|(_, place)| place.size == 1);
      matches!(step.op, Op::Cmp { value: NO_TEXT, .. })
         || read.is_some_and(|(_, place)| place.field() == Some(text))
   };
   let mut setters = calls[1..].iter().map(|call| call.callee);
   let mut texts = setters.by_ref().filter(|&callee| {
      callee != new
         && ix
            .func(callee)
            .is_ok_and(|func| func.plain_steps().iter().take(16).any(looks_at_text))
   });
   texts
      .next()
      .ok_or("nothing looks like ProgressBar::value_text")?;
   let named = ix.literal(b"::progress::ProgressBar");
   let finish = setters.find_map(|callee| {
      let inner = ix.func(callee).ok()?.calls();
      let mut reached = std::iter::once(callee).chain(inner);
      reached.find(|&func| named.starts_with(func))
   });

   let element = Element {
      make:   new,
      finish: finish.ok_or("nothing turns a ProgressBar into an element")?,
      bytes:  built.extent(8)?,
   };
   fits("ProgressBar", element.bytes, &[
      text + 24,
      scale + 1,
      animate + 1,
   ])?;
   Ok(Some(Progress {
      element,
      scale,
      value,
      least: value + 4,
      most,
   }))
}
