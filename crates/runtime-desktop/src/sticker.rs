use std::sync::OnceLock;

use phoenix_hook::image::Image;
use phoenix_sigs::locate::sticker::{
   self,
   PickerClose,
};

use crate::{
   detour::{
      Original,
      function_at,
      guarded,
   },
   host::nth_word,
   located::{
      self,
      LazyMap,
   },
   switches::{
      CodeSwitch,
      Flag,
   },
};

type SendCall = unsafe extern "C" fn(*mut u8, *mut u8, usize, usize, usize, usize, usize, usize);
type QueueCall = unsafe extern "C" fn(*mut u8, *mut u8, usize, usize);
type DropCall = unsafe extern "C" fn(*mut u8);
type ChangedCall = unsafe extern "C" fn(app: usize, view: u32, generation: u32);

static SEND: Original<SendCall> = Original::new();
static QUEUE: Original<QueueCall> = Original::new();
static CLOSE: OnceLock<PickerClose> = OnceLock::new();
static GATES: CodeSwitch = CodeSwitch::new("sticker gates");
static LOCKS: CodeSwitch = CodeSwitch::new("sticker locks");
static UPSELLS: CodeSwitch = CodeSwitch::new("sticker upsells");
static IS_ON: Flag = Flag::off();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   GATES.found(
      located::get("sticker::gates_that_lock", || sticker::gates_that_lock(ix)),
      "stickers that need Nitro lead to the ad",
   );
   let locks = located::get("sticker::lock_badges2", || sticker::lock_badges(ix));
   if let Ok(locks) = &locks {
      log::info!("sticker locks: {} lock badges found", locks.len());
   }
   LOCKS.found(locks, "locked stickers keep their lock");
   UPSELLS.found(
      located::get("sticker::picker_upsells2", || sticker::picker_upsells(ix)),
      "locked packs keep the Nitro look",
   );
   match located::get("sticker::picker_close3", || sticker::picker_close(ix)) {
      Ok(close) => {
         CLOSE.get_or_init(|| close);
      },
      Err(err) => log::warn!("sticker picker: {err}, it stays open after a plugin sends a sticker"),
   }
   match located::get("sticker::sends_sticker", || sticker::sends_sticker(ix)) {
      Ok(place) => {
         if unsafe { SEND.at_entry(image, place, sent, "sticker send") } {
            log::info!("stickers: following what is sent at {place:#x}");
         }
      },
      Err(err) => {
         return log::warn!("stickers: {err}, Phoenix sends them alone");
      },
   }
   match located::get("sticker::sticker_queue", || sticker::sticker_queue(ix)) {
      Ok(place) => {
         if unsafe { QUEUE.at_entry(image, place, queued, "sticker queue") } {
            log::info!("sticker queue: hooked @ {place:#x}");
         }
      },
      Err(err) => {
         log::warn!("sticker queue: {err}, stickers from the picker go straight to Phoenix");
      },
   }
}

pub fn set_active(on: bool) {
   if !IS_ON.turn(on) {
      return;
   }
   let switches = [
      SEND.is_hooked().then_some(&GATES),
      Some(&LOCKS),
      Some(&UPSELLS),
   ];
   for switch in switches.into_iter().flatten() {
      if on {
         switch.join();
      } else {
         switch.leave();
      }
   }
}

#[derive(Debug, PartialEq, Eq)]
struct Pick {
   sticker: u64,
   channel: u64,
}

impl Pick {
   unsafe fn read(pane: *const u8, sticker: *const u8) -> Option<Self> {
      const HAS_CHANNEL: u32 = 1;
      const CHANNEL: usize = 8;
      const STICKER: usize = 24;

      if pane.is_null() || sticker.is_null() {
         return None;
      }
      let (has_channel, channel, sticker) = unsafe {
         (
            pane.cast::<u32>().read_unaligned(),
            nth_word(pane, CHANNEL),
            nth_word(sticker, STICKER),
         )
      };
      let pick = Self {
         sticker: snowflake(sticker as u64)?,
         channel: snowflake(channel as u64)?,
      };
      (has_channel == HAS_CHANNEL).then_some(pick)
   }
}

fn snowflake(id: u64) -> Option<u64> {
   const LEAST: u64 = 1 << 32;
   const END: u64 = 1 << 63;

   (LEAST..END).contains(&id).then_some(id)
}

fn is_taken(pane: *const u8, sticker: *const u8) -> bool {
   let ask = || {
      let Some(pick) = (unsafe { Pick::read(pane, sticker) }) else {
         log::warn!("stickers: the sticker and channel aren't at their place");
         return false;
      };
      phoenix_runtime::wasm_sticker_pick(pick.sticker, Some(pick.channel))
   };
   IS_ON.is_on() && guarded(ask).unwrap_or(false)
}

unsafe fn close_picker(pane: *mut u8, context: usize) {
   let Some(found) = CLOSE.get().filter(|_| !pane.is_null() && context != 0) else {
      return;
   };
   guarded(|| unsafe {
      let picker = pane.offset(found.field);
      if u64::from(picker.cast::<u32>().read_unaligned()) == found.none {
         return;
      }
      function_at::<DropCall>(found.drop)(picker);
      picker.cast::<u64>().write_unaligned(found.none);
      let context = std::ptr::with_exposed_provenance::<u8>(context);
      let [view, generation] = context.add(8).cast::<[u32; 2]>().read_unaligned();
      function_at::<ChangedCall>(found.notify)(nth_word(context, 0), view, generation);
   });
}

unsafe extern "C" fn sent(
   pane: *mut u8,
   sticker: *mut u8,
   a: usize,
   b: usize,
   context: usize,
   c: usize,
   d: usize,
   e: usize,
) {
   if is_taken(pane, sticker) {
      unsafe { close_picker(pane, context) };
   } else {
      unsafe { SEND.function()(pane, sticker, a, b, context, c, d, e) };
   }
}

unsafe extern "C" fn queued(pane: *mut u8, sticker: *mut u8, a: usize, context: usize) {
   if is_taken(pane, sticker) {
      unsafe { close_picker(pane, context) };
   } else {
      unsafe { QUEUE.function()(pane, sticker, a, context) };
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const CHANNEL: u64 = 1_204_532_249_635_065_858;
   const STICKER: u64 = 749_054_660_769_218_631;

   fn read(tag: u64, channel: u64, sticker: u64) -> Option<Pick> {
      let pane = [tag, channel];
      let sticker = [0, 0, 0, sticker];
      unsafe { Pick::read(pane.as_ptr().cast(), sticker.as_ptr().cast()) }
   }

   #[test]
   fn a_pick_needs_a_sticker_and_a_channel() {
      let pick = Pick {
         sticker: STICKER,
         channel: CHANNEL,
      };
      assert_eq!(read(1, CHANNEL, STICKER), Some(pick));
      assert_eq!(read(0, CHANNEL, STICKER), None);
      assert_eq!(read(2, CHANNEL, STICKER), None);
      assert_eq!(read(1, 7, STICKER), None);
      assert_eq!(read(1, CHANNEL, 7), None);
      assert_eq!(
         unsafe { Pick::read([1_u64, 2].as_ptr().cast(), std::ptr::null()) },
         None
      );
   }

   #[test]
   fn an_id_is_neither_small_nor_negative() {
      assert_eq!(snowflake(u64::from(u32::MAX)), None);
      assert_eq!(snowflake(1 << 32), Some(1 << 32));
      assert_eq!(snowflake((1 << 63) - 1), Some((1 << 63) - 1));
      assert_eq!(snowflake(1 << 63), None);
   }
}
