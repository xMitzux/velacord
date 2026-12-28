use std::ops::RangeInclusive;

use crate::{
   Found,
   index::{
      Func,
      Index,
   },
   locate::http::vtable_slots,
};

const FUTURE: RangeInclusive<usize> = 1..=0x1_0000;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct GuildAfk {
   pub move_poll:       usize,
   pub disconnect_poll: usize,
}

pub fn dm_idle(ix: &Index<'_>) -> Found<usize> {
   let label = "call_idle_disconnect";
   ix.literal(label.as_bytes())
      .one(label)
      .and_then(|func| future_around(ix, func))
}

pub fn guild_afk(ix: &Index<'_>) -> Found<GuildAfk> {
   let module = ix.tracing("libdiscord_ops_voice::guild_afk_timeout");
   let logging = |label: &str| {
      let func = ix.literal(label.as_bytes()).and(&module).one(label)?;
      future_around(ix, func)
   };
   let (move_poll, disconnect_poll) = (logging("afk move")?, logging("afk disconnect")?);
   Ok(GuildAfk {
      move_poll,
      disconnect_poll,
   })
}

fn future_around(ix: &Index<'_>, logs: Func<'_>) -> Found<usize> {
   let is_poll = |func: &Func<'_>| !vtable_slots(ix, func.start, FUTURE).is_empty();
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
