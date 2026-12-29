use std::{
   ffi::c_void,
   ptr,
   sync::{
      OnceLock,
      atomic::{
         AtomicU64,
         Ordering,
      },
   },
   thread,
   time::Duration,
};

use phoenix_hook::image::Image;
use phoenix_runtime::lists::{
   self,
   SideList,
};
use phoenix_sigs::locate::channel::{
   self,
   ChannelRow,
};

#[cfg(x86_desktop)] use crate::members::rows_cache;
#[cfg(any(x86_desktop, target_os = "macos"))]
use crate::redraw::{
   self,
   Target,
};
use crate::{
   accessories::{
      self,
      Side,
   },
   channel_line,
   detour::{
      Original,
      guarded,
   },
   gpui::{
      self,
      Piece,
      RawElement,
   },
   host::word_at,
   located::{
      self,
      LazyMap,
   },
   members::{
      CHANNELS,
      MIN_SNOWFLAKE,
   },
   modal,
   place,
   soon::Soon,
};

#[cfg(x86_desktop)] mod buttons;
#[cfg(x86_desktop)] mod start;

type SetPart = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void;
type SetPartSeeing =
   unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, usize) -> *mut c_void;

static SET_LABEL: Original<SetPart> = Original::new();
static ROW: OnceLock<ChannelRow> = OnceLock::new();
static DRAWN: AtomicU64 = AtomicU64::new(0);

pub fn hooked() -> bool {
   channel_line::hooked() || SET_LABEL.is_hooked()
}

pub fn redraw_soon() {
   static LATER: Soon = Soon::new("velacord-channel-redraw", redraw_when_still);

   #[cfg(x86_desktop)]
   rows_cache::mark_channels();
   #[cfg(any(x86_desktop, target_os = "macos"))]
   if redraw::invalidate(&[Target::Channels]) {
      return;
   }
   if !LATER.ask() {
      accessories::invalidate_discord_windows();
   }
}

fn redraw_when_still() {
   const FRAME: Duration = Duration::from_millis(34);

   let is_still = |()| {
      let before = DRAWN.load(Ordering::Relaxed);
      thread::sleep(FRAME);
      DRAWN.load(Ordering::Relaxed) == before
   };
   if [(), ()].map(is_still).contains(&true) {
      accessories::invalidate_discord_windows();
   }
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   if !gpui::supports_accessories() {
      log::warn!("desktop channels: GPUI text/push primitives unavailable, skipping");
      return;
   }
   gpui::locate_svg(ix);
   channel_line::install(image, ix);
   let row = match located::get("channel::channel_row", || channel::channel_row(ix)) {
      Ok(row) => ROW.get_or_init(|| row),
      Err(err) => {
         log::warn!("desktop channels: {err}, skipping");
         return;
      },
   };
   if row.state.args.is_none() {
      log::warn!("desktop channels: no window in the row, animated icons stay still");
   }
   hook_label(image, row);
   #[cfg(x86_desktop)]
   {
      buttons::install(image, ix);
      start::install(image, row.start);
   }
}

#[cfg(x86_desktop)]
fn hook_label(image: &Image<'static>, row: &ChannelRow) {
   use phoenix_hook::x86::Abi;

   const WHAT: &str = "desktop channels: channel name hook failed";

   let frame = row.state.frame.island(Abi::of(image).arg(3));
   if unsafe {
      SET_LABEL.at_call_in(
         image,
         row.naming.call,
         &frame,
         set_label as SetPartSeeing,
         WHAT,
      )
   } {
      redraw::watch(Target::Channels);
      log::info!(
         "desktop channels: hooked the channel name @ {:#x}",
         row.naming.call
      );
   }
}

#[cfg(x86_desktop)]
unsafe extern "C" fn set_label(
   out: *mut c_void,
   item: *mut c_void,
   name: *mut c_void,
   frame: usize,
) -> *mut c_void {
   let item = unsafe { SET_LABEL.function()(out, item, name) };
   unsafe { decorate(item, ptr::with_exposed_provenance(frame)) };
   item
}

#[cfg(arm64_desktop)]
fn hook_label(image: &Image<'static>, row: &ChannelRow) {
   const RETURN: u32 = 3;
   const WHAT: &str = "desktop channels: label setter hook failed";

   let detour = set_label as SetPartSeeing;
   if unsafe { SET_LABEL.at_builder_in(image, row.naming.func, RETURN, detour, WHAT) } {
      log::info!(
         "desktop channels: hooked the label setter {:#x} for the call @ {:#x}",
         row.naming.func,
         row.naming.call
      );
   }
}

#[cfg(arm64_desktop)]
unsafe extern "C" fn set_label(
   made: *mut c_void,
   row: *mut c_void,
   text: *mut c_void,
   from: usize,
) -> *mut c_void {
   const CALL_BYTES: usize = 4;

   let item = unsafe { SET_LABEL.function()(made, row, text) };
   if let Some(row) = ROW.get().filter(|row| row.naming.call + CALL_BYTES == from) {
      let frame = text.cast_const().cast::<u8>().wrapping_sub(row.name);
      unsafe { decorate(item, frame) };
   }
   item
}

#[derive(Clone, Copy)]
struct View {
   window: *mut c_void,
   app:    *mut c_void,
}

impl View {
   unsafe fn of(row: &ChannelRow, frame: *const u8) -> Self {
      let slots = row.state.args.filter(|_| !frame.is_null());
      let read = |slot| ptr::with_exposed_provenance_mut(unsafe { word_at(frame, slot) });
      slots.map_or(
         Self {
            window: ptr::null_mut(),
            app:    ptr::null_mut(),
         },
         |slots| {
            Self {
               window: read(slots.window),
               app:    read(slots.app),
            }
         },
      )
   }

   fn draw(self, draw: impl FnOnce()) {
      guarded(|| gpui::with_app(self.app, draw));
      if gpui::take_animation_drawn() {
         unsafe { modal::request_animation_frame(self.window, self.app) };
      }
   }
}

unsafe fn decorate(item: *mut c_void, frame: *const u8) {
   DRAWN.fetch_add(1, Ordering::Relaxed);
   let Some(row) = ROW.get() else {
      return;
   };
   let view = unsafe { View::of(row, frame) };
   #[cfg(any(x86_desktop, target_os = "macos"))]
   unsafe {
      redraw::observe_app(view.app);
      redraw::capture(Target::Channels, view.window);
      redraw::remember_list_window(view.window);
   }
   #[cfg(x86_desktop)]
   {
      start::fade_after(None);
      buttons::forget();
   }
   if frame.is_null() {
      return;
   }
   let id = unsafe { word_at(frame, row.state.channel) } as u64;
   if id < MIN_SNOWFLAKE {
      return;
   }
   place::list_channel(id);
   if item.is_null() {
      return;
   }
   if lists::faded(SideList::Channels, id) {
      #[cfg(x86_desktop)]
      start::fade_after(Some((item, row.start)));
      unsafe { fade(item, row.label, true) };
   }
   let Some(marks) = marks_of(id) else {
      return;
   };
   #[cfg(x86_desktop)]
   let marks = buttons::take_end(id, marks, view);
   if marks.is_empty() {
      return;
   }
   let label = unsafe { part_of(item, row.label) };
   view.draw(|| {
      const GAP: f32 = 4.0;

      gpui::decorate_label(label, &marks.start, &marks.end, GAP);
   });
}

const unsafe fn part_of(item: *mut c_void, slot: usize) -> *mut RawElement {
   unsafe { item.byte_add(slot) }.cast()
}

unsafe fn fade(item: *mut c_void, slot: usize, shrink: bool) {
   const LEFT: f32 = 0.58;

   if !item.is_null() {
      let part = unsafe { part_of(item, slot) };
      guarded(|| gpui::fade(part, LEFT, shrink));
   }
}

pub fn note_drawn(id: u64) {
   #[cfg(x86_desktop)]
   rows_cache::adopt_current(id, rows_cache::List::Channels);
   DRAWN.fetch_add(1, Ordering::Relaxed);
   place::list_channel(id);
}

#[derive(Default)]
pub struct Marks {
   pub start: Vec<Piece>,
   pub end:   Vec<Piece>,
}

impl Marks {
   const fn is_empty(&self) -> bool {
      self.start.is_empty() && self.end.is_empty()
   }

   pub fn moving(&self) -> bool {
      let pieces = self.start.iter().chain(&self.end);
      let mut icons = pieces.flat_map(|piece| &piece.icons);
      icons.any(|icon| icon.uri.is_none() && icon.frames.len() > 1)
   }
}

pub fn marks_of(id: u64) -> Option<Marks> {
   let mut marks = Marks::default();
   let decorated = CHANNELS.active().then(|| CHANNELS.lookup(id));
   for item in decorated.flatten().into_iter().flatten() {
      let side = match item.side {
         Side::Start => &mut marks.start,
         Side::End => &mut marks.end,
      };
      if !item.text.is_empty() || !item.icons.is_empty() {
         side.push(item.piece());
      }
   }
   let marked = lists::marks(SideList::Channels, id);
   let marked = marked.iter().flat_map(|marks| marks.iter());
   marks.end.extend(marked.map(accessories::mark_piece));
   (!marks.is_empty()).then_some(marks)
}

pub fn draw_next_frame() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   if let Some((window, app)) = redraw::listed_window().zip(redraw::app_on_this_thread()) {
      unsafe { modal::request_animation_frame(window, app) };
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::gpui::Icon;

   fn piece(uri: Option<&str>, frames: usize) -> Piece {
      Piece {
         text:  String::new(),
         color: None,
         icons: vec![Icon {
            frames:     vec!["a.svg"; frames].into(),
            frame_time: 100,
            color:      None,
            uri:        uri.map(Into::into),
            radius:     0,
            tip:        None,
         }],
      }
   }

   #[test]
   fn only_our_own_icons_with_several_frames_move() {
      let moving = |start: Vec<Piece>, end: Vec<Piece>| Marks { start, end }.moving();
      assert!(!moving(vec![piece(None, 1)], vec![]));
      assert!(moving(vec![piece(None, 1)], vec![piece(None, 2)]));
      assert!(moving(vec![piece(None, 2)], vec![]));
      assert!(!moving(vec![piece(Some("https://a/b.gif"), 2)], vec![]));
   }

   #[test]
   fn marks_on_one_side_are_enough() {
      let marks = |start: Vec<Piece>, end: Vec<Piece>| Marks { start, end };
      assert!(marks(vec![], vec![]).is_empty());
      assert!(!marks(vec![piece(None, 1)], vec![]).is_empty());
      assert!(!marks(vec![], vec![piece(None, 1)]).is_empty());
   }

   #[test]
   fn the_window_comes_from_the_frame() {
      let row = |args| {
         ChannelRow {
            draw:   0,
            naming: channel::Naming { call: 0, func: 0 },
            state:  channel::RowState {
               frame: phoenix_sigs::locate::Frame::Stack,
               channel: 0,
               args,
            },
            name:   0,
            label:  0,
            start:  None,
         }
      };
      let slots = channel::PaintArgs {
         window: 8,
         app:    16,
      };
      let frame = [1_usize, 2, 3];
      let frame = frame.as_ptr().cast();
      let seen = |args, frame| {
         let view = unsafe { View::of(&row(args), frame) };
         [view.window.addr(), view.app.addr()]
      };
      assert_eq!(seen(Some(slots), frame), [2, 3]);
      assert_eq!(seen(None, frame), [0, 0]);
      assert_eq!(seen(Some(slots), ptr::null()), [0, 0]);
   }
}
