use std::ops::RangeInclusive;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
   },
   locate::http::slots_in_vtable,
};

const FUTURE: RangeInclusive<usize> = 1..=0x1_0000;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ServerAfk {
   pub move_check:  usize,
   pub leave_check: usize,
}

pub fn direct_call_idle(ix: &CodeMap<'_>) -> Found<usize> {
   let label = "call_idle_disconnect";
   ix.literal(label.as_bytes())
      .one(label)
      .and_then(|func| future_around(ix, func))
}

pub fn server_call_idle(ix: &CodeMap<'_>) -> Found<ServerAfk> {
   let module = ix.tracing("libdiscord_ops_voice::guild_afk_timeout");
   let logging = |label: &str| {
      let func = ix.literal(label.as_bytes()).and(&module).one(label)?;
      future_around(ix, func)
   };
   let (move_check, leave_check) = (logging("afk move")?, logging("afk disconnect")?);
   Ok(ServerAfk {
      move_check,
      leave_check,
   })
}

fn future_around(ix: &CodeMap<'_>, logs: Func<'_>) -> Found<usize> {
   let is_poll = |func: &Func<'_>| !slots_in_vtable(ix, func.start, FUTURE).is_empty();
   if is_poll(&logs) {
      return Ok(logs.start);
   }
   let outer = logs
      .callers()
      .one(&format!("the function around {logs:?}"))?;
   is_poll(&outer)
      .then_some(outer.start)
      .ok_or_else(|| format!("{logs:?} and {outer:?} around it are no Future::poll"))
}
