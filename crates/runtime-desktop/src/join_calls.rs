use std::{
   panic,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   own_voice,
   wasm_voice_join,
};
use phoenix_sigs::locate::join_calls;

use crate::{
   detour::Original,
   located::{
      self,
      LazyMap,
      OrWarn,
   },
   switches::Flag,
};

type JoinEntry = unsafe extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize);

const MOST: usize = 4;
const GUARDS: [JoinEntry; MOST] = [guard::<0>, guard::<1>, guard::<2>, guard::<3>];

static JOINS: [Original<JoinEntry>; MOST] = [const { Original::new() }; MOST];
static CHANNEL_AT: OnceLock<usize> = OnceLock::new();
static ALL_GUARDED: Flag = Flag::off();
static PLUGINS_ASK: Flag = Flag::off();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("voice_join::voice_join", || join_calls::join_calls(ix));
   let Some(found) = found.or_warn("voice join", "") else {
      return;
   };
   let count = found.joins.len();
   if count > MOST || found.channel_arg >= 8 {
      return log::warn!(
         "voice join: {count} ways to join, channel in argument {}, too many",
         found.channel_arg
      );
   }
   CHANNEL_AT.get_or_init(|| found.channel_arg);
   let guarded = JOINS
      .iter()
      .zip(GUARDS)
      .zip(&found.joins)
      .filter(|&((original, guard), &join)| unsafe {
         original.at_entry(image, join, guard, "voice join")
      })
      .count();
   if guarded == count {
      ALL_GUARDED.turn(true);
      log::info!("voice join: {guarded} places are guarded");
   } else {
      log::warn!("voice join: only {guarded} of {count} joins hooked, plugins are not asked");
   }
}

pub fn ready() -> bool {
   ALL_GUARDED.is_on()
}

pub fn let_plugins_listen(active: bool) {
   PLUGINS_ASK.turn(active);
}

fn may_join(channel: u64) -> bool {
   if own_voice::placed_in(channel) {
      log::info!("voice join: Discord already has you in this channel, plugins were not asked");
      return true;
   }
   panic::catch_unwind(|| wasm_voice_join(channel)).unwrap_or(true)
}

unsafe extern "C" fn guard<const WAY: usize>(
   a: usize,
   b: usize,
   c: usize,
   d: usize,
   e: usize,
   f: usize,
   g: usize,
   h: usize,
) {
   let join = JOINS[WAY].function();
   let channel = [a, b, c, d, e, f, g, h][*CHANNEL_AT.wait()];
   if !PLUGINS_ASK.is_on() || may_join(channel as u64) {
      unsafe { join(a, b, c, d, e, f, g, h) }
   }
}
