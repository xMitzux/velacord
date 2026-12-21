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
   sticker::{
      self,
      PickerClose,
   },
};

type SendFn = unsafe extern "C" fn(*mut u8, *mut u8, usize, usize, usize, usize, usize, usize);
type QueueFn = unsafe extern "C" fn(*mut u8, *mut u8, usize, usize);
type DropFn = unsafe extern "C" fn(*mut u8);
type NotifyFn = unsafe extern "C" fn(usize, u32, u32);

const CHANNEL_TAG: usize = 0;
const CHANNEL_SOME: u32 = 1;
const CHANNEL_ID: usize = 8;
const STICKER_ID: usize = 0x18;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static JS: AtomicBool = AtomicBool::new(false);
static WASM: AtomicBool = AtomicBool::new(false);
static SEND: OnceLock<SendFn> = OnceLock::new();
static QUEUE: OnceLock<QueueFn> = OnceLock::new();
static GATES: OnceLock<Vec<CodePatch>> = OnceLock::new();
static LOCKS: OnceLock<Vec<CodePatch>> = OnceLock::new();
static CLOSE: OnceLock<PickerClose> = OnceLock::new();
static UPSELLS: OnceLock<Vec<CodePatch>> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   match crate::located::get("sticker::locked_gates", || sticker::locked_gates(ix)) {
      Ok(gates) => {
         let _ = GATES.set(gates);
      },
      Err(err) => log::warn!("sticker gates: {err}, stickers needing Nitro show the ad"),
   }
   match crate::located::get("sticker::lock_badges2", || sticker::lock_badges(ix)) {
      Ok(locks) => {
         log::info!("sticker locks: {} lock badges found", locks.len());
         let _ = LOCKS.set(locks);
      },
      Err(err) => log::warn!("sticker locks: {err}, locked stickers keep their lock"),
   }
   match crate::located::get("sticker::picker_upsells2", || sticker::picker_upsells(ix)) {
      Ok(upsells) => {
         let _ = UPSELLS.set(upsells);
      },
      Err(err) => log::warn!("sticker upsells: {err}, locked packs keep the Nitro look"),
   }
   match crate::located::get("sticker::picker_close3", || sticker::picker_close(ix)) {
      Ok(close) => {
         let _ = CLOSE.set(close);
      },
      Err(err) => log::warn!("sticker picker: {err}, it stays open after a plugin sends a sticker"),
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
   let func = match crate::located::get("sticker::sticker_queue", || sticker::sticker_queue(ix)) {
      Ok(func) => func,
      Err(err) => {
         log::warn!("sticker queue: {err}, stickers from the picker go straight to Phoenix");
         return;
      },
   };
   if let Some(original) =
      unsafe { crate::hook::<QueueFn>(image, func, queue as *const () as usize, "sticker queue") }
   {
      let _ = QUEUE.set(original);
      log::info!("sticker queue: hooked @ {func:#x}");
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
   let Some(state) = phoenix_runtime::state() else {
      return;
   };
   let write = |patches: &[CodePatch], what: &str| {
      for patch in patches {
         let bytes = if active { patch.patched } else { patch.shipped };
         if let Err(err) = unsafe { state.image.write_code(patch.site, &bytes[..patch.len]) } {
            log::error!("{what}: {err}");
         }
      }
   };
   if let (Some(gates), Some(_)) = (GATES.get(), SEND.get()) {
      write(gates, "sticker gates");
   }
   if let Some(locks) = LOCKS.get() {
      write(locks, "sticker locks");
   }
   if let Some(upsells) = UPSELLS.get() {
      write(upsells, "sticker upsells");
   }
}

unsafe fn close_picker(pane: *mut u8, cx: usize) {
   let Some(close) = CLOSE.get() else {
      return;
   };
   if pane.is_null() || cx == 0 {
      return;
   }
   let _ = std::panic::catch_unwind(|| unsafe {
      let field = pane.wrapping_offset(close.field);
      let tag = field.cast::<u32>().read_unaligned();
      if u64::from(tag) == close.none {
         return;
      }
      std::mem::transmute::<usize, DropFn>(close.drop)(field);
      field.cast::<u64>().write_unaligned(close.none);
      let cx = cx as *const u8;
      std::mem::transmute::<usize, NotifyFn>(close.notify)(
         cx.cast::<usize>().read_unaligned(),
         cx.add(8).cast::<u32>().read_unaligned(),
         cx.add(0xC).cast::<u32>().read_unaligned(),
      );
   });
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

fn taken(pane: *const u8, sticker: *const u8) -> bool {
   ACTIVE.load(Ordering::Acquire)
      && std::panic::catch_unwind(|| {
         let Some((id, channel)) = (unsafe { read(pane, sticker) }) else {
            log::warn!("sticker send: no sticker and channel where expected");
            return false;
         };
         phoenix_runtime::wasm_sticker_pick(id, Some(channel))
            || phoenix_runtime::engine()
               .is_some_and(|engine| crate::js::ui::pick_sticker(&engine, id, channel))
      })
      .unwrap_or(false)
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
   if taken(pane, sticker) {
      unsafe { close_picker(pane, a4) };
      return;
   }
   unsafe { original(pane, sticker, a2, a3, a4, a5, a6, a7) };
}

extern "C" fn queue(pane: *mut u8, sticker: *mut u8, a2: usize, a3: usize) {
   let original = *QUEUE.wait();
   if taken(pane, sticker) {
      unsafe { close_picker(pane, a3) };
      return;
   }
   unsafe { original(pane, sticker, a2, a3) };
}
