use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Isa,
      Line,
      flow::Val,
   },
   pick::Pick,
};

const ID: &[u8] = b"post-bar-stuck";
const FILL: &[u8] = b"post-bar-fill";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PostBar {
   pub named: usize,
   pub style: usize,
}

fn naming_calls<T: Copy + Ord>(
   ix: &CodeMap<'_>,
   id: &[u8],
   what: &str,
   read: impl Fn(&Func<'_>, &Body, &Line<'_>, usize) -> Option<T>,
) -> Found<T> {
   let mut found = Vec::new();
   for text in ix.text(id) {
      let named = [Val::Addr(text), Val::Imm(id.len() as u64)];
      for func in ix.loaders(text..text + 1) {
         let body = func.flat_body();
         let calls = body.calls();
         let calls = calls.filter(|(line, _)| [line.arg(1), line.arg(2)] == named);
         found.extend(calls.filter_map(|(line, callee)| read(&func, &body, &line, callee)));
      }
   }
   found.into_iter().agreed(what)
}

pub fn post_bar(ix: &CodeMap<'_>) -> Found<PostBar> {
   if ix.isa == Isa::Aarch64 {
      return Err("this isn't looked up on arm64 so far".to_owned());
   }
   let call = naming_calls(ix, ID, "post bar name call", |func, _, line, writer| {
      super::rows::hookable(ix, line.step).then_some((func.start, line.step.at, writer))
   });
   let (bar, named, writer) = call?;
   let opens = ix.func(writer)?.calls();
   let setters = ix.func(bar)?.callees();
   let setters = setters.filter(|setter| setter.start != writer).into_iter();
   let accesses = setters.flat_map(|setter| setter.callees()).filter(|inner| {
      let first = inner.steps().iter().find_map(|step| step.op.callee());
      inner.start != writer
         && !opens.contains(&inner.start)
         && first.is_some_and(|first| opens.contains(&first))
   });
   let used = accesses.map(|access| access.start).modes().into_iter();
   Ok(PostBar {
      named,
      style: used.single("post bar style access")?,
   })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PostFill {
   pub shown: usize,
   pub drawn: usize,
   pub empty: usize,
}

pub fn post_fill(ix: &CodeMap<'_>) -> Found<PostFill> {
   let bar = ix.function(post_bar(ix)?.named);
   let rows = bar.ok_or("the post bar has no function")?.callers();
   let call = naming_calls(ix, FILL, "post bar fill", |func, body, line, wrapper| {
      let calls = func.calls_near().into_iter();
      let (shown, _) = calls
         .filter(|&(_, callee)| rows.starts_with(callee))
         .lone()?;
      let earlier = body.calls().take_while(|(before, _)| before.at < line.at);
      Some((shown, wrapper, earlier.last()?.1))
   });
   let (shown, wrapper, empty) = call?;
   let inner = ix.func(wrapper)?.callees();
   let inner = inner.iter().map(|func| (func.callers().len(), func.start));
   let (_, drawn) = inner.min().ok_or("the post bar fill calls nothing")?;
   Ok(PostFill {
      shown,
      drawn,
      empty,
   })
}
