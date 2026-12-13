use crate::{
   Found,
   index::Index,
};

const ENTER_DEPTH: &[u8] = b"reached max `enter` depth";
const WRAPPER_MOST: usize = 0x100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TokioContext {
   pub try_current:     usize,
   pub try_set_current: usize,
}

pub fn tokio_context(ix: &Index<'_>) -> Found<TokioContext> {
   let setters = ix.literal(ENTER_DEPTH);
   if setters.is_empty() {
      return Err("no function loads the enter depth panic".to_owned());
   }
   let mut entered = Vec::new();
   for setter in setters.iter() {
      for caller in setter.callers() {
         let calls = caller.calls();
         if caller.size() <= WRAPPER_MOST && calls.len() <= 4 && calls.get(1) == Some(&setter.start)
         {
            entered.push((caller, calls[0], *setter));
         }
      }
   }
   entered.sort_by_key(|(func, ..)| func.start);
   entered.dedup_by_key(|(func, ..)| func.start);
   let (try_set_current, context, setter) = match <[_; 1]>::try_from(entered) {
      Ok([only]) => only,
      Err(found) => {
         return Err(format!(
            "{} small callers of set_current read a thread-local first",
            found.len()
         ));
      },
   };
   let shared = setter.calls();
   let current = ix
      .func(context)?
      .callers()
      .filter(|func| {
         let calls = func.calls();
         func.start != try_set_current.start
            && func.size() <= WRAPPER_MOST
            && calls.first() == Some(&context)
            && calls.len() <= 4
            && calls[1..].iter().any(|callee| *callee != context && shared.contains(callee))
      })
      .one("try_current")?;
   Ok(TokioContext {
      try_current:     current.start,
      try_set_current: try_set_current.start,
   })
}
