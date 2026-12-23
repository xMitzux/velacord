use std::{
   ffi::c_void,
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         AtomicU64,
         AtomicUsize,
         Ordering,
      },
      mpsc,
   },
   time::Duration,
};

use phoenix_hook::image::Image;
use phoenix_runtime::lists::{
   self,
   SideList,
};
use phoenix_sigs::locate::channel;

#[cfg(any(x86_desktop, target_os = "macos"))]
use crate::redraw::{self, Target};
use crate::{
   accessories::Side,
   gpui,
   members::{
      CHANNELS,
      MIN_SNOWFLAKE,
   },
};

type LabelFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void;

static ORIG_LABEL: OnceLock<LabelFn> = OnceLock::new();
static ORIG_START: OnceLock<LabelFn> = OnceLock::new();
static CHANNEL_SLOT: AtomicUsize = AtomicUsize::new(0);
static LABEL_SLOT: AtomicUsize = AtomicUsize::new(0);
static START_SLOT: AtomicUsize = AtomicUsize::new(0);

struct Leading {
   item:   *mut c_void,
   pieces: Vec<gpui::Piece>,
   window: *mut c_void,
   app:    *mut c_void,
}

thread_local! {
   static LEADING: std::cell::Cell<Option<Leading>> = const { std::cell::Cell::new(None) };
}
static ARGS: OnceLock<channel::RenderArgs> = OnceLock::new();

const GAP: f32 = 4.0;

static RENDERS: AtomicU64 = AtomicU64::new(0);

pub fn redraw_soon() {
   const FRAME: Duration = Duration::from_millis(34);
   static PENDING: AtomicBool = AtomicBool::new(false);
   static WORKER: OnceLock<mpsc::Sender<()>> = OnceLock::new();
   #[cfg(any(x86_desktop, target_os = "macos"))]
   if redraw::invalidate(&[Target::Channels]) {
      return;
   }
   if PENDING.swap(true, Ordering::AcqRel) {
      return;
   }
   let worker = WORKER.get_or_init(|| {
      let (tx, rx) = mpsc::channel::<()>();
      let _ = std::thread::Builder::new()
         .name("velacord-channel-redraw".to_owned())
         .spawn(move || {
            while rx.recv().is_ok() {
               PENDING.store(false, Ordering::Release);
               let start = RENDERS.load(Ordering::Relaxed);
               std::thread::sleep(FRAME);
               let mid = RENDERS.load(Ordering::Relaxed);
               std::thread::sleep(FRAME);
               if mid == start || RENDERS.load(Ordering::Relaxed) == mid {
                  crate::accessories::invalidate_discord_windows();
               }
            }
         });
      tx
   });
   if worker.send(()).is_err() {
      PENDING.store(false, Ordering::Release);
      crate::accessories::invalidate_discord_windows();
   }
}

pub fn hooked() -> bool {
   ORIG_LABEL.get().is_some() || arm64_hooked()
}

#[cfg(arm64_desktop)]
fn arm64_hooked() -> bool {
   arm64::hooked()
}

#[cfg(not(arm64_desktop))]
const fn arm64_hooked() -> bool {
   false
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   if !gpui::supports_accessories() {
      log::warn!("desktop channels: GPUI text/push primitives unavailable, skipping");
      return;
   }
   gpui::locate_svg(ix);
   let row = match crate::located::get("channel::channel_row", || channel::channel_row(ix)) {
      Ok(row) => row,
      Err(err) => {
         log::warn!("desktop channels: {err}, skipping");
         return;
      },
   };
   CHANNEL_SLOT.store(row.channel, Ordering::Release);
   LABEL_SLOT.store(row.label, Ordering::Release);
   if let Some(args) = row.args {
      let _ = ARGS.set(args);
   } else {
      log::warn!("desktop channels: no window in the row, animated icons stay still");
   }
   if !crate::X86_CODE {
      #[cfg(arm64_desktop)]
      arm64::hook(image, &row);
      return;
   }
   let Some(target) = image
      .read(row.site, 6)
      .and_then(|code| phoenix_hook::x86::call_target(image, code, row.site))
      .map(|(_, callee)| callee)
   else {
      log::warn!("desktop channels: no call at {:#x}, skipping", row.site);
      return;
   };
   let _ = ORIG_LABEL.set(unsafe { std::mem::transmute::<usize, LabelFn>(target) });
   let frame = row.frame.island(phoenix_hook::x86::Abi::of(image).arg(3));
   match unsafe { image.hook_call(row.site, &frame, label_detour as *const () as usize) } {
      Ok(_) => {
         #[cfg(any(x86_desktop, target_os = "macos"))]
         redraw::watch(Target::Channels);
         log::info!("desktop channels: hooked the channel name @ {:#x}", row.site);
      },
      Err(err) => log::warn!("desktop channels: channel name hook failed: {err}"),
   }
   match row.start {
      Some(start) => hook_start(image, start),
      None if matches!(phoenix_hook::x86::Abi::of(image), phoenix_hook::x86::Abi::SysV) => {
         log::info!("desktop channels: leading decorations draw before the name on System V");
      },
      None => {
         log::warn!("desktop channels: no start slot, leading decorations draw before the name");
      },
   }
}

fn hook_start(image: &Image<'static>, start: channel::StartSlot) {
   START_SLOT.store(start.slot, Ordering::Release);
   match unsafe { image.hook_call(start.site, &[], start_detour as *const () as usize) } {
      Ok(orig) => {
         let _ = ORIG_START.set(unsafe { std::mem::transmute::<usize, LabelFn>(orig) });
         log::info!("desktop channels: hooked the start slot @ {:#x}", start.site);
      },
      Err(err) => log::warn!("desktop channels: start slot hook failed: {err}"),
   }
}

unsafe extern "C" fn label_detour(
   out: *mut c_void,
   item: *mut c_void,
   name: *mut c_void,
   frame: *const u8,
) -> *mut c_void {
   let Some(orig) = ORIG_LABEL.get().copied() else {
      return out;
   };
   let item = unsafe { orig(out, item, name) };
   unsafe { decorate(item, frame) };
   item
}

unsafe fn decorate(item: *mut c_void, frame: *const u8) {
   RENDERS.fetch_add(1, Ordering::Relaxed);
   let (window, app) = unsafe { render_args(frame) };
   #[cfg(any(x86_desktop, target_os = "macos"))]
   unsafe {
      redraw::observe_app(app);
      redraw::capture(Target::Channels, window);
      redraw::remember_list_window(window);
   }
   LEADING.set(None);
   if frame.is_null() {
      return;
   }
   let channel_id = unsafe {
      frame
         .add(CHANNEL_SLOT.load(Ordering::Relaxed))
         .cast::<u64>()
         .read_unaligned()
   };
   if channel_id < MIN_SNOWFLAKE {
      return;
   }
   crate::place::list_channel(channel_id);
   if !(CHANNELS.active() || lists::marking(SideList::Channels)) || item.is_null() {
      return;
   }
   let Some(mut pieces) = pieces_for(channel_id) else {
      return;
   };
   if ORIG_START.get().is_some() {
      LEADING.set(Some(Leading {
         item,
         pieces: std::mem::take(&mut pieces.leading),
         window,
         app,
      }));
   } else {
      pieces.start.splice(0..0, pieces.leading.drain(..));
   }
   if !pieces.start.is_empty() || !pieces.end.is_empty() {
      unsafe {
         wrap(item, &LABEL_SLOT, &pieces.start, &pieces.end, window, app);
      }
   }
}

unsafe fn wrap(
   item: *mut c_void,
   slot: &AtomicUsize,
   start: &[gpui::Piece],
   end: &[gpui::Piece],
   window: *mut c_void,
   app: *mut c_void,
) {
   #[expect(clippy::cast_ptr_alignment, reason = "the slot is a word-aligned field of the item")]
   let slot = unsafe {
      item
         .cast::<u8>()
         .add(slot.load(Ordering::Relaxed))
         .cast::<gpui::RawAnyElement>()
   };
   let _ = std::panic::catch_unwind(|| {
      gpui::with_app(app, || gpui::decorate_label(slot, start, end, GAP))
   });
   if gpui::take_animation_drawn() {
      unsafe { crate::modal::request_animation_frame(window, app) };
   }
}

unsafe extern "C" fn start_detour(
   out: *mut c_void,
   item: *mut c_void,
   element: *mut c_void,
) -> *mut c_void {
   let Some(orig) = ORIG_START.get().copied() else {
      return out;
   };
   let leading = LEADING.take().filter(|leading| leading.item == out);
   let item = unsafe { orig(out, item, element) };
   if let Some(leading) = leading
      && !leading.pieces.is_empty()
      && !item.is_null()
   {
      unsafe {
         wrap(item, &START_SLOT, &leading.pieces, &[], leading.window, leading.app);
      }
   }
   item
}

unsafe fn render_args(frame: *const u8) -> (*mut c_void, *mut c_void) {
   if let Some(args) = ARGS.get()
      && !frame.is_null()
   {
      unsafe {
         (
            frame.add(args.window).cast::<*mut c_void>().read_unaligned(),
            frame.add(args.app).cast::<*mut c_void>().read_unaligned(),
         )
      }
   } else {
      (std::ptr::null_mut(), std::ptr::null_mut())
   }
}

#[derive(Default)]
struct Pieces {
   leading: Vec<gpui::Piece>,
   start:   Vec<gpui::Piece>,
   end:     Vec<gpui::Piece>,
}

fn pieces_for(channel_id: u64) -> Option<Pieces> {
   let items = if CHANNELS.active() {
      CHANNELS.lookup(channel_id).unwrap_or_default()
   } else {
      Vec::new()
   };
   let mut pieces = Pieces::default();
   for item in items
      .iter()
      .filter(|item| !item.text.is_empty() || !item.icons.is_empty())
   {
      match item.side {
         Side::Leading => &mut pieces.leading,
         Side::Start => &mut pieces.start,
         Side::End => &mut pieces.end,
      }
      .push(item.piece());
   }
   if let Some(marks) = lists::marks(SideList::Channels, channel_id) {
      pieces.end.extend(marks.iter().map(crate::accessories::mark_piece));
   }
   let drawn = !pieces.leading.is_empty() || !pieces.start.is_empty() || !pieces.end.is_empty();
   drawn.then_some(pieces)
}

#[cfg(arm64_desktop)]
mod arm64 {
   use std::{
      ffi::c_void,
      sync::{
         OnceLock,
         atomic::{
            AtomicUsize,
            Ordering,
         },
      },
   };

   use phoenix_hook::image::Image;
   use phoenix_sigs::locate::channel::ChannelRow;

   use crate::channels::{
      LabelFn,
      decorate,
   };

   static ORIG_SETTER: OnceLock<LabelFn> = OnceLock::new();

   pub fn hooked() -> bool {
      ORIG_SETTER.get().is_some()
   }
   static ROW_RETURN: AtomicUsize = AtomicUsize::new(0);
   static NAME_SLOT: AtomicUsize = AtomicUsize::new(0);

   pub fn hook(image: &Image<'static>, row: &ChannelRow) {
      ROW_RETURN.store(row.site + 4, Ordering::Release);
      NAME_SLOT.store(row.name, Ordering::Release);
      let detour = setter_detour as *const () as usize;
      match unsafe { image.hook_sret_entry(row.setter, detour, Some(3)) } {
         Ok(orig) => {
            let _ = ORIG_SETTER.set(unsafe { std::mem::transmute::<usize, LabelFn>(orig) });
            log::info!(
               "desktop channels: hooked the label setter {:#x} for the call @ {:#x}",
               row.setter,
               row.site
            );
         },
         Err(err) => log::warn!("desktop channels: label setter hook failed: {err}"),
      }
   }

   unsafe extern "C" fn setter_detour(
      out: *mut c_void,
      item: *mut c_void,
      name: *mut c_void,
      ret: usize,
   ) -> *mut c_void {
      let Some(orig) = ORIG_SETTER.get().copied() else {
         return out;
      };
      let item = unsafe { orig(out, item, name) };
      if ret == ROW_RETURN.load(Ordering::Relaxed) {
         let frame = name
            .cast::<u8>()
            .cast_const()
            .wrapping_sub(NAME_SLOT.load(Ordering::Relaxed));
         unsafe { decorate(item, frame) };
      }
      item
   }
}
