use std::{
   ffi::c_void,
   sync::{
      Arc,
      Condvar,
      Mutex,
      MutexGuard,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU64,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use crate::gpui::{
   self,
   BtnSize,
   BtnVariant,
   RawDiv,
   RcFnVtbl,
   argb_to_hsla,
   gpui_px,
};

pub const DURATION: Duration = Duration::from_secs(5);

const MAX_SHOWN: usize = 3;
const MAX_KEPT: usize = 50;
const WIDTH: f32 = 400.0;
const WIDE: f32 = 460.0;
const MARGIN: f32 = 16.0;
const FALLBACK_TICK: Duration = Duration::from_millis(250);

const PICTURE: f32 = 40.0;
const LOGO: f32 = 18.0;
const BRAND: u32 = 0xFF7C_5CF6;
const TILE: u32 = 0xFF1C_1936;
const MARK: u32 = 0xFFB7_9CFF;
const PICTURE_RADIUS: f32 = 10.0;

const POSITION_ABSOLUTE: u8 = 1;
const CURSOR_POINTING_HAND: u8 = 5;

#[derive(Clone)]
pub struct Picture {
   pub url:   String,
   pub round: bool,
}

#[derive(Clone)]
pub struct Notice {
   pub source:    String,
   pub title:     String,
   pub body:      Option<String>,
   pub accent:    Option<u32>,
   pub duration:  Option<Duration>,
   pub pressable: bool,
   pub picture:   Option<Picture>,
   pub actions:   Vec<NoticeAction>,
}

#[derive(Clone)]
pub struct NoticeAction {
   pub label:   String,
   pub primary: bool,
   pub run:     Arc<dyn Fn() + Send + Sync>,
}

impl NoticeAction {
   pub fn new(label: &str, primary: bool, run: impl Fn() + Send + Sync + 'static) -> Self {
      Self {
         label: label.to_owned(),
         primary,
         run: Arc::new(run),
      }
   }
}

const ACTION_BITS: u32 = 8;

impl Notice {
   pub fn plain(source: &str, title: &str, body: Option<&str>) -> Self {
      Self {
         source:    source.to_owned(),
         title:     title.to_owned(),
         body:      body.map(str::to_owned),
         accent:    None,
         duration:  Some(DURATION),
         pressable: false,
         picture:   None,
         actions:   Vec::new(),
      }
   }
}

struct Shown {
   id:     u64,
   notice: Arc<Notice>,
   until:  Option<Instant>,
}

static READY: AtomicBool = AtomicBool::new(false);
static SHOWN: Mutex<Vec<Shown>> = Mutex::new(Vec::new());
static WAKE: Condvar = Condvar::new();

fn shown() -> MutexGuard<'static, Vec<Shown>> {
   SHOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn enable(native_animation: bool) {
   if READY.swap(true, Ordering::AcqRel) {
      return;
   }
   std::thread::spawn(move || expire(native_animation));
   phoenix_ui_desktop::show_in_app(|title, body| {
      show(Notice::plain("Velacord", title, body)).is_some()
   });
}

pub fn show_when_ready(notice: Notice, wait: Duration) -> Option<u64> {
   let until = Instant::now() + wait;
   while !READY.load(Ordering::Acquire) && Instant::now() < until {
      std::thread::sleep(Duration::from_millis(250));
   }
   show(notice)
}

pub fn show(notice: Notice) -> Option<u64> {
   static NEXT: AtomicU64 = AtomicU64::new(1);

   if !READY.load(Ordering::Acquire) {
      return None;
   }
   let id = NEXT.fetch_add(1, Ordering::Relaxed);
   {
      let mut shown = shown();
      shown.push(Shown {
         id,
         notice: Arc::new(notice),
         until: None,
      });
      let extra = shown.len().saturating_sub(MAX_KEPT);
      shown.drain(..extra);
   }
   crate::modal::refresh_overlays();
   Some(id)
}

#[expect(
   clippy::significant_drop_tightening,
   reason = "the condvar waits take the guard"
)]
fn expire(native_animation: bool) {
   let mut animate_at = None;
   loop {
      let mut shown = shown();
      let now = Instant::now();
      let before = shown.len();
      shown.retain(|shown| shown.until.is_none_or(|until| until > now));
      let waiting = shown.len().saturating_sub(MAX_SHOWN);
      if !native_animation && shown[waiting..].iter().any(|shown| shown.until.is_some()) {
         animate_at.get_or_insert(now + FALLBACK_TICK);
      } else {
         animate_at = None;
      }
      if shown.len() != before || animate_at.is_some_and(|at| at <= now) {
         animate_at = None;
         drop(shown);
         crate::modal::refresh_overlays();
         continue;
      }
      let next = shown
         .iter()
         .filter_map(|shown| shown.until)
         .chain(animate_at)
         .min();
      drop(match next {
         Some(until) => {
            WAKE
               .wait_timeout(shown, until - now)
               .unwrap_or_else(PoisonError::into_inner)
               .0
         },
         None => WAKE.wait(shown).unwrap_or_else(PoisonError::into_inner),
      });
   }
}

pub fn dismiss(id: u64) {
   shown().retain(|shown| shown.id != id);
   crate::modal::refresh_overlays();
}

pub fn is_shown(id: u64) -> bool {
   shown().iter().any(|shown| shown.id == id)
}

pub fn remove_plugin(plugin: &str) {
   let mut shown = shown();
   let before = shown.len();
   shown.retain(|shown| shown.notice.source != plugin);
   if shown.len() != before {
      drop(shown);
      crate::modal::refresh_overlays();
   }
}

static BUTTON_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: std::ptr::null(),
   size:          size_of::<u64>(),
   align:         align_of::<u64>(),
   call_once:     button_callback as *const c_void,
   call_mut:      button_callback as *const c_void,
   call:          button_callback as *const c_void,
   extra:         std::ptr::null(),
};

unsafe extern "C" fn button_callback(
   self_ptr: *const u64,
   _event: *const c_void,
   _window: *mut c_void,
   _app: *mut c_void,
) {
   if self_ptr.is_null() {
      return;
   }
   let _ = std::panic::catch_unwind(|| {
      let id = unsafe { *self_ptr };
      dismiss(id);
      std::thread::spawn(move || crate::js::ui::press_notice(id));
   });
}

static ACTION_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: std::ptr::null(),
   size:          size_of::<u64>(),
   align:         align_of::<u64>(),
   call_once:     action_callback as *const c_void,
   call_mut:      action_callback as *const c_void,
   call:          action_callback as *const c_void,
   extra:         std::ptr::null(),
};

unsafe extern "C" fn action_callback(
   self_ptr: *const u64,
   _event: *const c_void,
   _window: *mut c_void,
   _app: *mut c_void,
) {
   if self_ptr.is_null() {
      return;
   }
   let _ = std::panic::catch_unwind(|| {
      let packed = unsafe { *self_ptr };
      let (id, index) = (packed >> ACTION_BITS, packed & ((1 << ACTION_BITS) - 1));
      let run = shown()
         .iter()
         .find(|shown| shown.id == id)
         .and_then(|shown| shown.notice.actions.get(usize::try_from(index).ok()?))
         .map(|action| Arc::clone(&action.run));
      dismiss(id);
      if let Some(run) = run {
         std::thread::spawn(move || run());
      }
   });
}

static CLOSE_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: noop_drop as *const c_void,
   size:          0,
   align:         1,
   call_once:     close_press as *const c_void,
   call_mut:      close_press as *const c_void,
   call:          close_press as *const c_void,
   extra:         std::ptr::null(),
};

const unsafe extern "C" fn noop_drop(_data: *mut u8) {}

unsafe fn close_press(
   data: *const u8,
   _event: *mut u8,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   _app: *mut u8,
) {
   let _ = std::panic::catch_unwind(|| {
      if phase == crate::modal::PHASE_BUBBLE && crate::modal::hovered(hitbox, window) {
         dismiss(data as u64);
      }
   });
}

fn push_close(header: RawDiv, id: u64) -> Option<RawDiv> {
   let muted = crate::mana_theme::color_to_argb(crate::mana_theme::velacord_palette().text_muted);
   let mut cross = text("\u{d7}", muted, 20.0)?;
   gpui::style_div(&mut cross, |s| {
      s.lengths(&[s.at.padding[1], s.at.padding[3]], gpui_px(4.0));
      s.set(s.at.mouse_cursor, CURSOR_POINTING_HAND);
   });
   crate::modal::listen_mouse_down(&mut cross, id as *mut u8, &CLOSE_VTBL)
      .then(|| gpui::push_div(header, cross))
}

fn waiting_pill(waiting: usize) -> Option<RawDiv> {
   let pal = crate::mana_theme::velacord_palette();
   let mut pill = text(
      &format!("+{waiting} more"),
      crate::mana_theme::color_to_argb(pal.text_muted),
      12.0,
   )?;
   gpui::style_div(&mut pill, |s| {
      s.lengths(&[s.at.padding[0], s.at.padding[2]], gpui_px(2.0));
      s.lengths(&[s.at.padding[1], s.at.padding[3]], gpui_px(8.0));
      s.lengths(&s.at.corner_radii, gpui_px(10.0));
      s.lengths(&s.at.border_widths, gpui_px(1.0));
      s.hsla(s.at.border_color, crate::mana_theme::color_to_hsla(pal.border, None));
      s.solid_background(surface());
   });
   let row = gpui::push_div(gpui::h_row(0.0, true)?, gpui::raw_div()?);
   Some(gpui::push_div(row, pill))
}

fn surface() -> [f32; 4] {
   crate::mana_theme::color_to_hsla(crate::mana_theme::velacord_palette().bg_code, Some(0.98))
}

fn text(text: &str, argb: u32, font_px: f32) -> Option<RawDiv> {
   weighted(text, argb, font_px, None)
}

fn weighted(text: &str, argb: u32, font_px: f32, weight: Option<f32>) -> Option<RawDiv> {
   let mut div = gpui::raw_div()?;
   gpui::style_div(&mut div, |s| {
      s.length(s.at.font_size, gpui_px(font_px));
      s.length(s.at.line_height, gpui_px(font_px + 5.0));
      s.hsla(s.at.text_color, argb_to_hsla(argb));
      if let (Some(field), Some(weight)) = (s.at.font_weight, weight) {
         s.float(field, weight);
      }
   });
   let mut any = gpui::str_to_any(text)?;
   gpui::push_any(&mut div, &mut any).then_some(div)
}

fn logo_badge() -> Option<RawDiv> {
   crate::brand::mark(LOGO).or_else(drawn_badge)
}

fn drawn_badge() -> Option<RawDiv> {
   const ALIGN_CENTER: u8 = 4;
   const JUSTIFY_CENTER: u8 = 3;
   let mut mark = weighted("V", MARK, 11.0, Some(800.0))?;
   gpui::style_div(&mut mark, |s| {
      s.length(s.at.line_height, gpui_px(LOGO));
   });
   let mut badge = gpui::h_row(0.0, false)?;
   gpui::style_div(&mut badge, |s| {
      s.length(s.at.size[0], gpui_px(LOGO));
      s.length(s.at.size[1], gpui_px(LOGO));
      s.lengths(&s.at.corner_radii, gpui_px(5.0));
      s.lengths(&s.at.border_widths, gpui_px(1.0));
      s.hsla(s.at.border_color, argb_to_hsla(BRAND));
      s.set(s.at.align_items, ALIGN_CENTER);
      s.set(s.at.justify_content, JUSTIFY_CENTER);
      s.solid_background(argb_to_hsla(TILE));
   });
   Some(gpui::push_div(badge, mark))
}

fn source_name(source: &str) -> String {
   if source.eq_ignore_ascii_case("velacord") {
      "Velacord".to_owned()
   } else {
      phoenix_runtime::display::display_name(source)
   }
}

fn header(notice: &Notice, id: u64) -> Option<RawDiv> {
   let pal = crate::mana_theme::velacord_palette();
   let muted = crate::mana_theme::color_to_argb(pal.text_muted);
   let mut brand = gpui::h_row(8.0, false)?;
   brand = gpui::push_div(brand, logo_badge()?);
   brand = gpui::push_div(
      brand,
      weighted(&source_name(&notice.source), muted, 12.0, Some(600.0))?,
   );
   let row = gpui::push_div(gpui::h_row(8.0, true)?, brand);
   push_close(row, id)
}

fn banner(slot: usize, id: u64, notice: &Notice, left: Option<f32>) -> Option<RawDiv> {
   const ALIGN_START: u8 = 2;
   let accent_hsla = notice.accent.map_or_else(|| argb_to_hsla(BRAND), argb_to_hsla);

   let mut words = gpui::raw_div()?;
   gpui::style_div(&mut words, |s| {
      s.length(s.at.min_size[0], gpui_px(0.0));
      s.float(s.at.flex_shrink, 1.0);
   });
   let body = notice.body.as_deref().unwrap_or_default();
   words = gpui::push_div(words, gpui::text_block(&notice.title, body)?);
   let mut heading = gpui::h_row(8.0, true)?;
   gpui::style_div(&mut heading, |s| s.set(s.at.align_items, ALIGN_START));
   let picture = notice.picture.as_ref().and_then(|picture| {
      let radius = if picture.round {
         PICTURE / 2.0
      } else {
         PICTURE_RADIUS
      };
      gpui::image_any(&picture.url, PICTURE, PICTURE, radius)
   });
   if let Some(mut picture) = picture {
      let mut lead = gpui::h_row(12.0, false)?;
      gpui::style_div(&mut lead, |s| {
         s.set(s.at.align_items, ALIGN_START);
         s.length(s.at.min_size[0], gpui_px(0.0));
         s.float(s.at.flex_shrink, 1.0);
      });
      gpui::push_any(&mut lead, &mut picture);
      heading = gpui::push_div(heading, gpui::push_div(lead, words));
   } else {
      heading = gpui::push_div(heading, words);
   }

   let mut card = gpui::v_stack(10.0)?;
   let edge = [accent_hsla[0], accent_hsla[1], accent_hsla[2], 0.45];
   gpui::style_div(&mut card, |s| {
      s.lengths(&s.at.padding, gpui_px(14.0));
      s.lengths(&s.at.corner_radii, gpui_px(12.0));
      s.lengths(&s.at.border_widths, gpui_px(1.0));
      s.hsla(s.at.border_color, edge);
      s.solid_background(surface());
   });
   card = gpui::push_div(card, header(notice, id)?);
   card = gpui::push_div(card, heading);
   if notice.pressable
      && let Some(open) = gpui::build_raw_button(
         &format!("velacord-notice-{slot}-open"),
         "Open",
         BtnVariant::Primary,
         BtnSize::Small,
         &raw const BUTTON_VTBL,
         id,
      )
   {
      let row = gpui::push_div(gpui::h_row(0.0, true)?, gpui::raw_div()?);
      card = gpui::push_div(card, gpui::push_raw_button(row, open));
   }
   if !notice.actions.is_empty() {
      let mut buttons = gpui::h_row(8.0, false)?;
      for (index, action) in notice.actions.iter().enumerate().take(1 << ACTION_BITS) {
         let variant = if action.primary {
            BtnVariant::Primary
         } else {
            BtnVariant::Secondary
         };
         if let Some(button) = gpui::build_raw_button(
            &format!("velacord-notice-{slot}-action-{index}"),
            &action.label,
            variant,
            BtnSize::Small,
            &raw const ACTION_VTBL,
            (id << ACTION_BITS) | index as u64,
         ) {
            buttons = gpui::push_raw_button(buttons, button);
         }
      }
      let row = gpui::push_div(gpui::h_row(0.0, true)?, gpui::raw_div()?);
      card = gpui::push_div(card, gpui::push_div(row, buttons));
   }
   if let Some(left) = left {
      let mut bar = gpui::raw_div()?;
      gpui::style_div(&mut bar, |s| {
         s.length(s.at.size[0], gpui::fraction(left));
         s.length(s.at.size[1], gpui_px(3.0));
         s.lengths(&s.at.corner_radii, gpui_px(2.0));
         s.solid_background(accent_hsla);
      });
      card = gpui::push_div(card, bar);
   }
   Some(card)
}

pub unsafe fn build(window: *mut c_void, app: *mut c_void) -> Option<RawDiv> {
   let now = Instant::now();
   let (up, waiting): (Vec<_>, usize) = {
      let mut shown = shown();
      let waiting = shown.len().saturating_sub(MAX_SHOWN);
      let mut started = false;
      for entry in &mut shown[waiting..] {
         if entry.until.is_none()
            && let Some(duration) = entry.notice.duration
         {
            entry.until = now.checked_add(duration);
            started |= entry.until.is_some();
         }
      }
      let up = shown[waiting..]
         .iter()
         .map(|shown| {
            let left = shown
               .until
               .zip(shown.notice.duration)
               .map(|(until, duration)| {
                  (until.saturating_duration_since(now).as_secs_f32()
                     / duration.as_secs_f32().max(f32::EPSILON))
                  .clamp(0.0, 1.0)
               });
            (shown.id, Arc::clone(&shown.notice), left)
         })
         .collect();
      drop(shown);
      if started {
         WAKE.notify_one();
      }
      (up, waiting)
   };
   if up.is_empty() {
      return None;
   }
   let width = if up.iter().any(|(_, notice, _)| notice.actions.len() > 2) {
      WIDE
   } else {
      WIDTH
   };
   let mut stack = gpui::v_stack(8.0)?;
   gpui::style_div(&mut stack, |s| {
      s.set(s.at.position, POSITION_ABSOLUTE);
      s.length(s.at.inset[1], gpui_px(MARGIN));
      s.length(s.at.inset[2], gpui_px(MARGIN));
      s.length(s.at.size[0], gpui_px(width));
   });
   crate::modal::swallow_presses(&mut stack);
   if waiting > 0 {
      stack = gpui::push_div(stack, waiting_pill(waiting)?);
   }
   let mut animating = false;
   for (slot, (id, notice, left)) in up.iter().enumerate() {
      if let Some(banner) = banner(slot, *id, notice, *left) {
         stack = gpui::push_div(stack, banner);
         animating |= left.is_some_and(|left| left > 0.0);
      }
   }
   if animating {
      unsafe { crate::modal::request_animation_frame(window, app) };
   }
   Some(stack)
}
