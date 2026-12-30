use crate::{
   Found,
   index::{
      CodeMap,
      Func,
   },
   pick::Pick,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ContextOfTokio {
   pub try_current:     usize,
   pub try_set_current: usize,
}

fn wrapper_calls(func: &Func<'_>) -> Option<Vec<usize>> {
   const LARGEST: usize = 0x100;
   const MOST: usize = 4;
   let calls = func.calls();
   (func.size() <= LARGEST && calls.len() <= MOST).then_some(calls)
}

pub fn context_of_tokio(ix: &CodeMap<'_>) -> Found<ContextOfTokio> {
   let setters = ix.literal(b"reached max `enter` depth");
   let wrapped = setters.iter().flat_map(|setter| {
      setter.callers().into_iter().filter_map(|wrapper| {
         match wrapper_calls(&wrapper)?[..] {
            [context, set, ..] if set == setter.start => Some((wrapper.start, context, set)),
            _ => None,
         }
      })
   });
   let (try_set_current, context, set) = wrapped.agreed("thread-local read before set_current")?;

   let shared = ix.func(set)?.calls();
   let reads_handle = |func: &Func<'_>| {
      wrapper_calls(func).is_some_and(|calls| {
         calls.split_first().is_some_and(|(first, rest)| {
            *first == context
               && rest
                  .iter()
                  .any(|call| *call != context && shared.contains(call))
         })
      })
   };
   let try_current = ix
      .func(context)?
      .callers()
      .filter(|func| func.start != try_set_current && reads_handle(func))
      .one("try_current")?
      .start;
   Ok(ContextOfTokio {
      try_current,
      try_set_current,
   })
}
