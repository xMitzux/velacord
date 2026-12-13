use std::sync::{
   OnceLock,
   atomic::{
      AtomicBool,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::{
   CodePatch,
   sticker,
};

type SendFn = unsafe extern "C" fn(*mut u8, *mut u8, usize, usize, usize, usize, usize, usize);

const CHANNEL_TAG: usize = 0;
const CHANNEL_SOME: u32 = 1;
const CHANNEL_ID: usize = 8;
const STICKER_ID: usize = 0x18;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static JS: AtomicBool = AtomicBool::new(false);
static WASM: AtomicBool = AtomicBool::new(false);
static SEND: OnceLock<SendFn> = OnceLock::new();
static GATES: OnceLock<[CodePatch; 2]> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   match crate::located::get("sticker::locked_gates", || sticker::locked_gates(ix)) {
      Ok(gates) => {
         let _ = GATES.set(gates);
      },
      Err(err) => log::warn!("sticker gates: {err}, stickers needing Nitro show the ad"),
   }
   let func = match crate::located::get("sticker::sticker_send", || sticker::sticker_send(ix)) {
      Ok(func) => func,
      Err(err) => {
         log::warn!("sticker send: {err}, stickers go straight to Phoenix");
         return;
      },
   };
   if let Some(original) =
      unsafe { crate::hook::<SendFn>(image, func, send as *const () as usize, "sticker send") }
   {
      let _ = SEND.set(original);
      log::info!("sticker send: hooked @ {func:#x}");
   }
}

pub fn set_active(active: bool) {
   JS.store(active, Ordering::Release);
   apply();
}

pub fn set_wasm(active: bool) {
   WASM.store(active, Ordering::Release);
   apply();
}

fn apply() {
   let active = JS.load(Ordering::Acquire) || WASM.load(Ordering::Acquire);
   if ACTIVE.swap(active, Ordering::AcqRel) == active {
      return;
   }
   let (Some(gates), Some(_), Some(state)) = (GATES.get(), SEND.get(), phoenix_runtime::state())
   else {
      return;
   };
   for gate in gates {
      let bytes = if active { gate.patched } else { gate.shipped };
      if let Err(err) = unsafe { state.image.write_code(gate.site, &bytes[..gate.len]) } {
         log::error!("sticker gates: {err}");
      }
   }
}

fn snowflake(id: u64) -> Option<u64> {
   (id > u64::from(u32::MAX) && id < 1 << 63).then_some(id)
}

unsafe fn read(pane: *const u8, sticker: *const u8) -> Option<(u64, u64)> {
   if pane.is_null() || sticker.is_null() {
      return None;
   }
   let (tag, channel, id) = unsafe {
      (
         pane.add(CHANNEL_TAG).cast::<u32>().read_unaligned(),
         pane.add(CHANNEL_ID).cast::<u64>().read_unaligned(),
         sticker.add(STICKER_ID).cast::<u64>().read_unaligned(),
      )
   };
   (tag == CHANNEL_SOME).then_some(())?;
   Some((snowflake(id)?, snowflake(channel)?))
}

extern "C" fn send(
   pane: *mut u8,
   sticker: *mut u8,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
) {
   let original = *SEND.wait();
   let taken = ACTIVE.load(Ordering::Acquire)
      && std::panic::catch_unwind(|| {
         let Some((id, channel)) = (unsafe { read(pane, sticker) }) else {
            log::warn!("sticker send: no sticker and channel where expected");
            return false;
         };
         phoenix_runtime::wasm_sticker_pick(id, Some(channel))
            || phoenix_runtime::engine()
               .is_some_and(|engine| crate::js::ui::pick_sticker(&engine, id, channel))
      })
      .unwrap_or(false);
   if taken {
      return;
   }
   unsafe { original(pane, sticker, a2, a3, a4, a5, a6, a7) };
}
