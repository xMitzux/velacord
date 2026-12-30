use std::{
   collections::HashMap,
   fs,
   io,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
      atomic::{
         AtomicBool,
         AtomicU32,
         Ordering,
      },
      mpsc::Sender,
   },
   thread,
   time::Duration,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::voice_volume::sites;

use crate::{
   detour::Original,
   located::{
      self,
      LazyMap,
      OrWarn,
   },
   switches::{
      Flag,
      locked,
   },
   threads,
};

type CurveCall = extern "C" fn(f32) -> f32;
type TopEntry = extern "C" fn(*mut u8, f32, f32, f32) -> *mut u8;
type ReadCall = extern "C" fn(*const u8, u64) -> f32;
type SetCall = extern "C" fn(usize, usize, u64, u8, f32, u8, u8, usize);
type KeepCall = extern "C" fn(*mut u8, usize, usize, usize, *mut u8, usize) -> *mut u8;
type VolumesOfCall = extern "C" fn(usize) -> *mut u8;
type Key = (u64, bool);

const SAVED: &str = "volume-boost.json";
const SYNC_TOP: f32 = 200.0;
const SYNC_STEP: f32 = 0.25;
const PENDING_PTR: usize = 56;
const PENDING_LEN: usize = 64;
const PENDING_SIZE: usize = 16;

const SLIDER_TOP: f32 = 200.0;
const MIN_FACTOR: f32 = 1.0;
const MAX_FACTOR: f32 = 5.0;

static FACTOR: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
static TO_SLIDER: Original<CurveCall> = Original::new();
static TOP: Original<TopEntry> = Original::new();
static TO_VOLUME: Original<CurveCall> = Original::new();
static READ_USER: Original<ReadCall> = Original::new();
static READ_STREAM: Original<ReadCall> = Original::new();
static SET: Original<SetCall> = Original::new();
static KEEP: Original<KeepCall> = Original::new();
static KEPT: OnceLock<(usize, usize)> = OnceLock::new();
static SAVER: OnceLock<Sender<()>> = OnceLock::new();
static READY: Flag = Flag::off();
static STEPPED: AtomicBool = AtomicBool::new(false);
static VOLUMES_OF: Original<VolumesOfCall> = Original::new();
static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);
static DIRTY: Flag = Flag::off();
static SEEN_SET: Flag = Flag::off();
static SEEN_KEEP: Flag = Flag::off();
static SEEN_READ: Flag = Flag::off();
static LOUD: LazyLock<Mutex<HashMap<Key, f32>>> = LazyLock::new(Mutex::default);

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>, home: &Path) {
   const SLIDER: &str = "volume boost slider";
   const VOLUME: &str = "volume boost volume";

   let found = located::get("voice_volume::sites", || sites(ix));
   let Some(found) = found.or_warn("volume boost", "") else {
      return;
   };
   let file = home.join(SAVED);
   *locked(&LOUD) = load(&file);
   keep_in(file);
   if let Some(saver) = threads::queue("volume-boost-save", plan_saving).or_warn("volume boost", "")
   {
      SAVER.get_or_init(|| saver);
   }
   KEPT.get_or_init(|| (found.kept_user, found.kept_volume));
   VOLUMES_OF.point_at(found.volumes_of);
   let hooked = unsafe {
      [
         TO_SLIDER.at_call(image, found.menu_to_slider, menu_position, SLIDER),
         TO_SLIDER.at_call(image, found.drawn_to_slider, to_slider, SLIDER),
         TO_SLIDER.at_call(image, found.keys_to_slider, to_slider, SLIDER),
         TO_VOLUME.at_call(image, found.keys_to_volume, to_volume, VOLUME),
         TO_VOLUME.at_call(image, found.dragged_to_volume, to_volume, VOLUME),
         TO_VOLUME.at_call(image, found.picked_to_volume, menu_volume, VOLUME),
         TOP.at_call(image, found.menu_top, menu_top, "volume boost top"),
         KEEP.at_call(image, found.keep_user, keep, "volume boost keep"),
         READ_USER.at_entry(image, found.user_volume, read_user, "volume boost user"),
         READ_STREAM.at_entry(
            image,
            found.stream_volume,
            read_stream,
            "volume boost stream",
         ),
         SET.at_entry(image, found.set_volume, set, "volume boost set"),
      ]
   };
   let missed = hooked.iter().filter(|&&hooked| !hooked).count();
   if missed > 0 {
      return log::warn!("volume boost: {missed} hooks missing, volumes stay as they are");
   }
   READY.turn(true);
   log::info!("volume boost: hooked {found:x?}");
}

fn plan_saving((): ()) {
   thread::sleep(Duration::from_secs(1));
   if DIRTY.turn(false) {
      let loud = locked(&LOUD);
      let list: Vec<_> = loud
         .iter()
         .map(|(&(user, stream), &volume)| (user, stream, volume))
         .collect();
      drop(loud);
      save(&list);
   }
}

fn keep_in(file: PathBuf) {
   *locked(&FILE) = Some(file);
}

pub fn moved(home: &Path) {
   keep_in(home.join(SAVED));
}

fn load(file: &Path) -> HashMap<Key, f32> {
   let Ok(text) = std::fs::read_to_string(file) else {
      return HashMap::new();
   };
   serde_json::from_str::<Vec<(u64, bool, f32)>>(&text)
      .unwrap_or_default()
      .into_iter()
      .filter(|&(_, _, volume)| volume.is_finite() && volume > SYNC_TOP)
      .map(|(user, stream, volume)| ((user, stream), volume))
      .collect()
}

fn save(list: &[(u64, bool, f32)]) {
   let Some(file) = locked(&FILE).clone() else {
      return;
   };
   let text = serde_json::to_string(list).map_err(io::Error::from);
   match text.and_then(|text| fs::write(file, text)) {
      Ok(()) => log::info!("volume boost: kept {} volumes", list.len()),
      Err(err) => log::warn!("volume boost: could not save: {err}"),
   }
}

fn remembered(key: Key) -> Option<f32> {
   locked(&LOUD).get(&key).copied()
}

fn remember(key: Key, volume: f32) {
   let mut loud = locked(&LOUD);
   let changed = if volume > SYNC_TOP {
      loud.insert(key, volume) != Some(volume)
   } else {
      loud.remove(&key).is_some()
   };
   drop(loud);
   if changed
      && DIRTY.turn(true)
      && let Some(saver) = SAVER.get()
      && saver.send(()).is_err()
   {
      log::warn!("volume boost: could not save: its thread has ended");
   }
}

fn louder(stored: f32, remembered: Option<f32>, factor: f32) -> f32 {
   match remembered {
      Some(volume) if factor > MIN_FACTOR && stored >= SYNC_TOP - SYNC_STEP => {
         volume.min(SLIDER_TOP * factor)
      },
      _ => stored,
   }
}

fn synced(volume: f32, stepped: bool) -> f32 {
   if volume <= SYNC_TOP {
      volume
   } else if stepped {
      SYNC_TOP - SYNC_STEP
   } else {
      SYNC_TOP
   }
}

fn boosted(key: Key, stored: f32) -> f32 {
   let volume = louder(stored, remembered(key), factor());
   if volume > stored && SEEN_READ.turn(true) {
      log::info!("volume boost: restored {volume:.0}% over {stored:.0}%");
   }
   volume
}

extern "C" fn keep(
   out: *mut u8,
   a2: usize,
   a3: usize,
   cx: usize,
   change: *mut u8,
   location: usize,
) -> *mut u8 {
   let (Some(original), Some(&(user_at, volume_at))) = (KEEP.known(), KEPT.get()) else {
      return out;
   };
   if READY.is_on() && !change.is_null() {
      unsafe {
         let user = change.add(user_at).cast::<u64>().read_unaligned();
         let at = change.add(volume_at).cast::<f32>();
         let volume = at.read_unaligned();
         if volume.is_finite() && volume >= 0.0 {
            if SEEN_KEEP.turn(true) {
               log::info!("volume boost: first user volume change {volume:.0}%");
            }
            remember((user, false), volume);
            at.write_unaligned(synced(volume, STEPPED.fetch_xor(true, Ordering::Relaxed)));
         }
      }
   }
   original(out, a2, a3, cx, change, location)
}

extern "C" fn read_user(settings: *const u8, user: u64) -> f32 {
   let Some(original) = READ_USER.known() else {
      return 100.0;
   };
   boosted((user, false), original(settings, user))
}

extern "C" fn read_stream(settings: *const u8, user: u64) -> f32 {
   let Some(original) = READ_STREAM.known() else {
      return 100.0;
   };
   boosted((user, true), original(settings, user))
}

#[expect(clippy::too_many_arguments, reason = "mirrors the store setter")]
extern "C" fn set(
   owner: usize,
   slot: usize,
   user: u64,
   stream: u8,
   volume: f32,
   a6: u8,
   a7: u8,
   cx: usize,
) {
   let Some(original) = SET.known() else {
      return;
   };
   if !volume.is_finite() || volume < 0.0 {
      original(owner, slot, user, stream, volume, a6, a7, cx);
      return;
   }
   if SEEN_SET.turn(true) {
      log::info!("volume boost: first volume change {volume:.0}%");
   }
   remember((user, stream != 0), volume);
   if volume <= SYNC_TOP {
      original(owner, slot, user, stream, volume, a6, a7, cx);
      return;
   }
   original(owner, slot, user, stream, SYNC_TOP, a6, a7, cx);
   if let Some(volumes_of) = VOLUMES_OF.known() {
      unsafe { keep_pending(volumes_of(cx), user, stream, volume) };
   }
}

unsafe fn keep_pending(store: *mut u8, user: u64, stream: u8, volume: f32) {
   if store.is_null() {
      return;
   }
   unsafe {
      let list = store.add(PENDING_PTR).cast::<*mut u8>().read_unaligned();
      let len = store.add(PENDING_LEN).cast::<usize>().read_unaligned();
      if list.is_null() || len > 4096 {
         return;
      }
      for at in 0..len {
         let entry = list.add(at * PENDING_SIZE);
         if entry.cast::<u64>().read_unaligned() == user && entry.add(8).read() == stream {
            entry.add(12).cast::<f32>().write_unaligned(volume);
            return;
         }
      }
   }
}

pub fn set_factor(factor: f32) -> bool {
   if !READY.is_on() {
      return false;
   }
   let factor = if factor.is_finite() {
      factor.clamp(MIN_FACTOR, MAX_FACTOR)
   } else {
      MIN_FACTOR
   };
   FACTOR.store(factor.to_bits(), Ordering::Release);
   true
}

fn factor() -> f32 {
   f32::from_bits(FACTOR.load(Ordering::Acquire))
}

fn position_of(volume: f32, original: CurveCall) -> f32 {
   if factor() > MIN_FACTOR && volume > SLIDER_TOP {
      volume
   } else {
      original(volume)
   }
}

fn volume_of(position: f32, original: CurveCall) -> f32 {
   if factor() > MIN_FACTOR && position > SLIDER_TOP {
      position.min(SLIDER_TOP * factor())
   } else {
      original(position.min(SLIDER_TOP))
   }
}

extern "C" fn menu_position(volume: f32) -> f32 {
   TO_SLIDER
      .known()
      .map_or(volume, |original| position_of(volume, original))
}

extern "C" fn menu_volume(position: f32) -> f32 {
   TO_VOLUME
      .known()
      .map_or(position, |original| volume_of(position, original))
}

extern "C" fn menu_top(out: *mut u8, least: f32, most: f32, value: f32) -> *mut u8 {
   let Some(original) = TOP.known() else {
      return out;
   };
   original(out, least, most * factor(), value)
}

extern "C" fn to_slider(volume: f32) -> f32 {
   TO_SLIDER.known().map_or(volume, |original| {
      let factor = factor();
      position_of(volume, original).min(SLIDER_TOP * factor) / factor
   })
}

extern "C" fn to_volume(position: f32) -> f32 {
   TO_VOLUME.known().map_or(position, |original| {
      volume_of(position * factor(), original)
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn quieter_stored_volumes_win() {
      assert_eq!(louder(40.0, Some(350.0), 2.0), 40.0);
      assert_eq!(louder(200.0, Some(350.0), 2.0), 350.0);
      assert_eq!(louder(199.75, Some(350.0), 2.0), 350.0);
      assert_eq!(louder(200.0, Some(900.0), 2.0), 400.0);
   }

   #[test]
   fn nothing_is_louder_without_a_factor() {
      assert_eq!(louder(200.0, Some(350.0), 1.0), 200.0);
      assert_eq!(louder(200.0, None, 5.0), 200.0);
   }

   #[test]
   fn discord_never_stores_more_than_its_own_top() {
      assert_eq!(synced(46.0, true), 46.0);
      assert_eq!(synced(350.0, false), 200.0);
      assert_eq!(synced(350.0, true), 199.75);
   }

   #[test]
   fn only_boosted_volumes_are_kept() {
      let key = (1, false);
      remember(key, 350.0);
      assert_eq!(remembered(key), Some(350.0));
      remember(key, 80.0);
      assert_eq!(remembered(key), None);
   }

   #[test]
   fn the_slider_says_what_you_hear() {
      extern "C" fn same(value: f32) -> f32 {
         value
      }
      FACTOR.store(2.0_f32.to_bits(), Ordering::Release);
      for percent in [32.0, 76.0, 200.0, 350.0, 400.0] {
         assert_eq!(position_of(volume_of(percent, same), same), percent);
      }
      assert_eq!(volume_of(900.0, same), 400.0);
      FACTOR.store(1.0_f32.to_bits(), Ordering::Release);
      assert_eq!(volume_of(304.0, same), 200.0);
   }
}
