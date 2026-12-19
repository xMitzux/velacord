use std::sync::{
   OnceLock,
   atomic::{
      AtomicBool,
      AtomicUsize,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::voice_join;

const MAX_SLOTS: usize = 4;
const ARGS: usize = 8;

type JoinFn = unsafe extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize);

static WASM_ACTIVE: AtomicBool = AtomicBool::new(false);
static READY: AtomicBool = AtomicBool::new(false);
static CHANNEL_ARG: AtomicUsize = AtomicUsize::new(1);
static ORIG_JOINS: [OnceLock<JoinFn>; MAX_SLOTS] = [const { OnceLock::new() }; MAX_SLOTS];

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("voice_join::voice_join", || voice_join::voice_join(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("voice join: {err}");
         return;
      },
   };
   if found.channel_arg >= ARGS || found.joins.len() > MAX_SLOTS {
      log::warn!(
         "voice join: {} joins with the channel at argument {} do not fit the detours",
         found.joins.len(),
         found.channel_arg
      );
      return;
   }
   CHANNEL_ARG.store(found.channel_arg, Ordering::Relaxed);

   let mut hooked = 0;
   for (slot, &addr) in found.joins.iter().enumerate() {
      if let Some(orig) =
         unsafe { crate::hook::<JoinFn>(image, addr, DETOURS[slot] as usize, "voice join") }
      {
         let _ = ORIG_JOINS[slot].set(orig);
         hooked += 1;
      }
   }
   if hooked != found.joins.len() {
      log::warn!(
         "voice join: hooked {hooked}/{} joins, leaving it off",
         found.joins.len()
      );
      return;
   }
   READY.store(true, Ordering::Release);
   log::info!("voice join: hooked {hooked} joins");
}

pub fn ready() -> bool {
   READY.load(Ordering::Acquire)
}

pub fn set_wasm_active(active: bool) {
   WASM_ACTIVE.store(active, Ordering::Release);
}

fn allow(channel_id: u64) -> bool {
   if !WASM_ACTIVE.load(Ordering::Acquire) {
      return true;
   }
   if phoenix_runtime::own_voice::placed_in(channel_id) {
      log::info!("voice join: Discord already has you in this channel, plugins were not asked");
      return true;
   }
   std::panic::catch_unwind(|| phoenix_runtime::wasm_voice_join(channel_id)).unwrap_or(true)
}

fn run_join(slot: usize, args: [usize; ARGS]) {
   let original = *ORIG_JOINS[slot].wait();
   let channel_id = args[CHANNEL_ARG.load(Ordering::Relaxed)] as u64;
   if !allow(channel_id) {
      return;
   }
   let [a0, a1, a2, a3, a4, a5, a6, a7] = args;
   unsafe { original(a0, a1, a2, a3, a4, a5, a6, a7) }
}

macro_rules! detours {
   ($($join:ident => $slot:expr),+ $(,)?) => {
      $(
         #[allow(clippy::too_many_arguments)]
         extern "C" fn $join(
            a0: usize,
            a1: usize,
            a2: usize,
            a3: usize,
            a4: usize,
            a5: usize,
            a6: usize,
            a7: usize,
         ) {
            run_join($slot, [a0, a1, a2, a3, a4, a5, a6, a7]);
         }
      )+

      const DETOURS: [*const (); MAX_SLOTS] = [$($join as *const (),)+];
   };
}

detours! {
   join_0 => 0,
   join_1 => 1,
   join_2 => 2,
   join_3 => 3,
}
