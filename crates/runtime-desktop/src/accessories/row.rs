use std::{
   cell::Cell,
   collections::BTreeSet,
   ffi::c_void,
   ptr,
   sync::{
      Mutex,
      OnceLock,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::gateway;
use phoenix_sigs::locate::message::MessageRow;

use super::{
   item::{
      RenderedAccessory,
      last,
   },
   known,
   redraw,
};
#[cfg(any(x86_desktop, target_os = "macos"))]
use crate::redraw::{
   self as drawing,
   Target,
};
use crate::{
   detour::guarded,
   double_click,
   gpui::{
      self,
      RawAnyElement,
   },
   switches::locked,
};

static ROW: OnceLock<MessageRow> = OnceLock::new();
static BLURRED: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

thread_local! {
   static RENDERING: Cell<u64> = const { Cell::new(0) };
}

pub fn current_rendering_message_id() -> u64 {
   RENDERING.get()
}

pub fn set_blurred(message: u64, blurred: bool) {
   let mut all = locked(&BLURRED);
   let is_changed = if blurred {
      all.insert(message)
   } else {
      all.remove(&message)
   };
   drop(all);
   if is_changed {
      redraw();
   }
}

pub fn install(image: &Image<'static>, row: MessageRow) -> bool {
   if !row.makes_element {
      log::warn!(
         "desktop accessories: this build's row render returns no AnyElement, so rows get no \
          accessories or double clicks"
      );
   }
   let row = ROW.get_or_init(|| row);
   #[cfg(arm64_desktop)]
   return arm64::install(image, row);
   #[cfg(not(arm64_desktop))]
   x86::install(image, row)
}

fn while_rendering<T>(message: u64, render: impl FnOnce() -> T) -> T {
   let outer = RENDERING.replace(message);
   let rendered = render();
   RENDERING.set(outer);
   rendered
}

unsafe fn seen_app(row: &MessageRow, arguments: &[usize]) -> *mut c_void {
   let argument = |at: usize| arguments.get(at).copied().unwrap_or(0);
   let app = row.args.and_then(|places| places.app).map_or(0, argument);
   let app = ptr::with_exposed_provenance_mut(app);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   unsafe {
      let window = row.args.map_or(0, |places| argument(places.window));
      drawing::observe_app(app);
      drawing::capture(Target::Messages, ptr::with_exposed_provenance_mut(window));
   }
   app
}

fn decorate(row: &MessageRow, drawn: *mut RawAnyElement, message: u64, app: *mut c_void) {
   if message == 0 || !row.makes_element {
      return;
   }
   if gateway::is_leaving(message) {
      leave_out(drawn);
      return;
   }
   double_click::wrap_row(drawn, message);
   if locked(&BLURRED).contains(&message) {
      blur(drawn);
   }
   if known::active() {
      add_items(drawn, message, app);
   }
}

fn add_items(drawn: *mut RawAnyElement, message: u64, app: *mut c_void) {
   let items = known::for_row(message);
   let tint = last(&items, |item| item.tint);
   #[cfg(x86_desktop)]
   let above_is_drawn = crate::above::placed(message);
   #[cfg(not(x86_desktop))]
   let above_is_drawn = false;
   let (header, lines) = items.into_iter().partition::<Vec<_>, _>(|item| item.header);
   let header = header.iter().map(RenderedAccessory::piece);
   let header = header.collect::<Vec<_>>();
   let lines = lines
      .into_iter()
      .filter(|item| item.has_line() && !(item.above && above_is_drawn));
   let lines = lines.map(RenderedAccessory::line).collect::<Vec<_>>();
   if tint.is_some() || !header.is_empty() || !lines.is_empty() {
      guarded(|| {
         gpui::with_app(app, || {
            gpui::wrap_with_accessories(drawn, &header, message, &lines, tint)
         })
      });
   }
}

fn leave_out(drawn: *mut RawAnyElement) {
   const DISPLAY_NONE: u8 = 3;

   let Some(mut unseen) = gpui::raw_div() else {
      return;
   };
   gpui::style_div(&mut unseen, |s| s.set(s.at.display, DISPLAY_NONE));
   let mut row = unsafe { drawn.read() };
   if gpui::push_any(&mut unseen, &mut row) {
      gpui::write_any(unseen, drawn);
   } else {
      unsafe { drawn.write(row) };
   }
}

#[cfg(x86_desktop)]
fn blur(drawn: *mut RawAnyElement) {
   const BLUR_PX: f32 = 10.0;

   unsafe {
      let blurred = crate::blur::blur_any(drawn.read(), BLUR_PX);
      drawn.write(blurred.unwrap_or_else(|row| row));
   }
}

#[cfg(not(x86_desktop))]
const fn blur(_: *mut RawAnyElement) {}

#[cfg(not(arm64_desktop))]
mod x86 {
   use phoenix_hook::image::Image;
   use phoenix_sigs::locate::message::MessageRow;

   use super::{
      ROW,
      decorate,
      seen_app,
      while_rendering,
   };
   use crate::{
      detour::Original,
      double_click::pane,
      gpui::RawAnyElement,
      host::word_at,
      rows,
   };

   type Render = unsafe extern "C" fn(
      out: *mut RawAnyElement,
      row: *const u8,
      a2: usize,
      a3: usize,
      s0: usize,
      s1: usize,
      s2: usize,
      s3: usize,
      s4: usize,
      s5: usize,
      s6: usize,
      #[cfg(not(windows))] f0: f32,
   ) -> *mut RawAnyElement;

   static RENDER: Original<Render> = Original::new();

   pub fn install(image: &Image<'static>, row: &MessageRow) -> bool {
      const WHAT: &str = "desktop accessories: MessageRow hook failed";

      let is_hooked = unsafe { RENDER.at_entry(image, row.draw, render, WHAT) };
      if is_hooked {
         #[cfg(any(x86_desktop, target_os = "macos"))]
         crate::redraw::watch(crate::redraw::Target::Messages);
         log::info!(
            "desktop accessories: hooked MessageRow render @ {:#x} (msg_id +{:#x})",
            row.draw,
            row.id
         );
      }
      is_hooked
   }

   unsafe fn message_in(at: &MessageRow, row: *const u8, a2: usize) -> u64 {
      if row.is_null() {
         return 0;
      }
      let id = unsafe { word_at(row, at.id) } as u64;
      pane::note(id, &[a2]);
      let counted = unsafe { word_at(row, at.message.at) };
      if counted != 0 {
         let message = std::ptr::with_exposed_provenance(counted + at.message.start);
         unsafe { rows::rendering(message, id) };
      }
      id
   }

   unsafe extern "C" fn render(
      out: *mut RawAnyElement,
      row: *const u8,
      a2: usize,
      a3: usize,
      s0: usize,
      s1: usize,
      s2: usize,
      s3: usize,
      s4: usize,
      s5: usize,
      s6: usize,
      #[cfg(not(windows))] f0: f32,
   ) -> *mut RawAnyElement {
      let at = ROW.wait();
      let arguments = [out.addr(), row.addr(), a2, a3, s0, s1, s2, s3, s4, s5, s6];
      let app = unsafe { seen_app(at, &arguments) };
      let message = unsafe { message_in(at, row, a2) };
      let returned = while_rendering(message, || unsafe {
         RENDER.function()(
            out,
            row,
            a2,
            a3,
            s0,
            s1,
            s2,
            s3,
            s4,
            s5,
            s6,
            #[cfg(not(windows))]
            f0,
         )
      });
      if !out.is_null() {
         decorate(at, out, message, app);
      }
      returned
   }
}

#[cfg(arm64_desktop)]
mod arm64 {
   use std::ops::Range;

   use phoenix_hook::image::Image;
   use phoenix_sigs::locate::message::MessageRow;

   use super::{
      ROW,
      decorate,
      seen_app,
      while_rendering,
   };
   use crate::{
      detour::Original,
      double_click::pane,
      gpui::RawAnyElement,
      headers::arm64::clear_last_name_node,
      host::word_at,
      rows,
   };

   const IDS: Range<u64> = 1 << 32..1 << 63;

   type Render = unsafe extern "C" fn(
      row: *const u8,
      a1: usize,
      a2: usize,
      a3: usize,
      a4: usize,
      a5: usize,
      a6: usize,
      a7: usize,
      f0: f64,
      f1: f64,
      f2: f64,
      f3: f64,
      s0: usize,
      s1: usize,
      s2: usize,
      s3: usize,
   ) -> RawAnyElement;

   static RENDER: Original<Render> = Original::new();

   pub fn install(image: &Image<'static>, row: &MessageRow) -> bool {
      const WHAT: &str = "desktop accessories: MessageRow hook failed";

      let is_hooked = unsafe { RENDER.at_entry(image, row.draw, render, WHAT) };
      if is_hooked {
         log::info!("desktop accessories: hooked MessageRow render {row:x?}");
      }
      is_hooked
   }

   unsafe fn message_in(at: &MessageRow, row: *const u8, arguments: &[usize]) -> Option<u64> {
      if row.is_null() {
         return None;
      }
      let counted = unsafe { word_at(row, at.message.at) };
      if counted == 0 {
         return None;
      }
      let message = std::ptr::with_exposed_provenance::<u8>(counted + at.message.start);
      let id = unsafe { word_at(message, at.message.id) } as u64;
      IDS.contains(&id).then(|| {
         unsafe { rows::rendering(message, id) };
         pane::note(id, arguments);
         id
      })
   }

   unsafe extern "C" fn render(
      row: *const u8,
      a1: usize,
      a2: usize,
      a3: usize,
      a4: usize,
      a5: usize,
      a6: usize,
      a7: usize,
      f0: f64,
      f1: f64,
      f2: f64,
      f3: f64,
      s0: usize,
      s1: usize,
      s2: usize,
      s3: usize,
   ) -> RawAnyElement {
      let at = ROW.wait();
      let arguments = [row.addr(), a1, a2, a3, a4, a5, a6, a7, s0, s1, s2, s3];
      let app = unsafe { seen_app(at, &arguments) };
      let message = unsafe { message_in(at, row, &[a1, a2, a3]) }.unwrap_or(0);
      clear_last_name_node();
      let mut drawn = while_rendering(message, || unsafe {
         RENDER.function()(
            row, a1, a2, a3, a4, a5, a6, a7, f0, f1, f2, f3, s0, s1, s2, s3,
         )
      });
      clear_last_name_node();
      decorate(at, &raw mut drawn, message, app);
      drawn
   }
}
