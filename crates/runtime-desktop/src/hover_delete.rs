use std::{
   collections::HashSet,
   panic,
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU64,
         Ordering,
      },
   },
   thread,
   time::Instant,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::hover_delete::{
   self,
   HoverDelete,
};

type BarFn = unsafe extern "C" fn(u64, *const *mut u8) -> *mut u8;
type AskFn = unsafe extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> u64;

const MENU_FRESH_MS: u64 = 1000;
const RECENT_KEPT: usize = 4;

static FOUND: OnceLock<HoverDelete> = OnceLock::new();
static BAR: OnceLock<BarFn> = OnceLock::new();
static READY: AtomicBool = AtomicBool::new(false);
static ON: AtomicBool = AtomicBool::new(false);
static ASK: OnceLock<AskFn> = OnceLock::new();
static SKIP_ASK: AtomicBool = AtomicBool::new(false);
static RECENT: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
static MENU_ID: AtomicU64 = AtomicU64::new(0);
static MENU_AT: AtomicU64 = AtomicU64::new(0);
static START: LazyLock<Instant> = LazyLock::new(Instant::now);
static IN_FLIGHT: LazyLock<Mutex<HashSet<u64>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

pub fn install(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found = match crate::located::get("hover_delete::hover_delete", || {
      hover_delete::hover_delete(ix)
   }) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("hover delete: {err}");
         return;
      },
   };
   let _ = FOUND.set(found);
   let bar_detour = bar_detour as *const () as usize;
   let Some(bar) = (unsafe {
      crate::detour::hook_call::<BarFn>(image, found.bar_call, bar_detour, "hover bar")
   }) else {
      return;
   };
   let _ = BAR.set(bar);
   READY.store(true, Ordering::Release);
   install_ask(image, ix);
   log::info!("hover delete: hooked the bar @ {:#x}", found.bar_call);
}

pub fn enable(on: bool) {
   ON.store(on, Ordering::Release);
   if !on {
      RECENT
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .clear();
   }
}

pub fn ready() -> bool {
   READY.load(Ordering::Acquire)
}

unsafe extern "C" fn bar_detour(kind: u64, parts: *const *mut u8) -> *mut u8 {
   let orig = *BAR.wait();
   if let Some(found) = FOUND
      .get()
      .filter(|_| ON.load(Ordering::Acquire) && !parts.is_null())
   {
      let props = unsafe { parts.read() };
      if !props.is_null() {
         let shown = panic::catch_unwind(|| unsafe { show(found, props) }).unwrap_or(false);
         if shown {
            note_shown(unsafe { props.add(found.message).cast::<u64>().read_unaligned() });
         }
      }
   }
   unsafe { orig(kind, parts) }
}

unsafe fn show(found: &HoverDelete, props: *mut u8) -> bool {
   if unsafe { props.add(found.can_delete).read() } == 0 {
      return false;
   }
   if unsafe { props.add(found.delete).read() } != 0 {
      return false;
   }
   unsafe { props.add(found.delete).write(1) };
   true
}

fn note_shown(id: u64) {
   let now = millis();
   let mut recent = RECENT.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(at) = recent.iter().position(|&(seen, _)| seen == id) {
      recent.remove(at);
   } else if recent.len() >= RECENT_KEPT {
      recent.remove(0);
   }
   recent.push((id, now));
}

fn millis() -> u64 {
   u64::try_from(START.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub fn menu_opened(message: u64) {
   if message == 0 || !ON.load(Ordering::Acquire) {
      return;
   }
   MENU_ID.store(message, Ordering::Release);
   MENU_AT.store(millis(), Ordering::Release);
}

pub fn watching() -> bool {
   ON.load(Ordering::Acquire) && SKIP_ASK.load(Ordering::Acquire)
}

fn from_trash(message: u64) -> bool {
   if !SKIP_ASK.load(Ordering::Acquire) || !ON.load(Ordering::Acquire) {
      return false;
   }
   let shown_at = RECENT
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .find(|&&(seen, _)| seen == message)
      .map(|&(_, at)| at);
   let Some(shown_at) = shown_at else {
      return false;
   };
   if MENU_ID.load(Ordering::Acquire) != message {
      return true;
   }
   let menu_at = MENU_AT.load(Ordering::Acquire);
   millis().saturating_sub(menu_at) > MENU_FRESH_MS && menu_at < shown_at
}

fn install_ask(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found =
      match crate::located::get("hover_delete::delete_ask", || hover_delete::delete_ask(ix)) {
         Ok(found) => found,
         Err(err) => {
            log::warn!("hover delete: {err}, the trash button asks first");
            return;
         },
      };
   let detour = ask_detour as *const () as usize;
   let Some(ask) = (unsafe { crate::hook::<AskFn>(image, found.ask, detour, "delete question") })
   else {
      return;
   };
   let _ = ASK.set(ask);
   SKIP_ASK.store(true, Ordering::Release);
   log::info!(
      "hover delete: hooked the delete question @ {:#x}",
      found.ask
   );
}

unsafe extern "C" fn ask_detour(
   pane: u64,
   channel: u64,
   message: u64,
   fourth: u64,
   fifth: u64,
   sixth: u64,
   seventh: u64,
   eighth: u64,
) -> u64 {
   let orig = *ASK.wait();
   let skip = panic::catch_unwind(|| from_trash(message)).unwrap_or(false);
   if !skip {
      return unsafe {
         orig(
            pane, channel, message, fourth, fifth, sixth, seventh, eighth,
         )
      };
   }
   delete_now(channel, message);
   0
}

fn delete_now(channel: u64, message: u64) {
   if !IN_FLIGHT
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(message)
   {
      return;
   }
   let spawned = thread::Builder::new()
      .name("velacord-quick-delete".to_owned())
      .spawn(move || {
         let result = send_delete(channel, message);
         IN_FLIGHT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&message);
         if let Err(reason) = result {
            log::warn!("hover delete: {reason}");
            phoenix_runtime::toast(&format!("Delete failed: {reason}"));
         }
      });
   if let Err(err) = spawned {
      IN_FLIGHT
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .remove(&message);
      log::warn!("hover delete: no thread: {err}");
      phoenix_runtime::toast("Delete failed: Velacord could not start the request");
   }
}

fn send_delete(channel: u64, message: u64) -> Result<(), String> {
   let platform = phoenix_runtime::platform().ok_or("Velacord is not ready yet")?;
   let path = format!("/channels/{channel}/messages/{message}");
   let response = platform
      .discord("DELETE", &path, Vec::new(), Vec::new())
      .map_err(|err| err.to_string())?;
   if (200..300).contains(&response.status) {
      Ok(())
   } else {
      Err(format!("Discord returned HTTP {}", response.status))
   }
}
