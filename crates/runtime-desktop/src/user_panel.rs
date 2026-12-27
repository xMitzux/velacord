use std::{
   cell::{
      Cell,
      RefCell,
   },
   ffi::c_void,
   panic::{
      self,
      AssertUnwindSafe,
   },
   ptr,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicUsize,
         Ordering,
      },
      mpsc,
   },
};

use phoenix_hook::image::Image;

use crate::{
   gpui::{
      RawDiv,
      RcFnVtbl,
      W_FULL,
      gpui_px,
      gpui_rems,
      h_row,
      image_any,
      push_any,
      push_div,
      raw_div,
      str_to_any,
      style_div,
      svg_any,
      text_block,
      v_stack,
   },
   mana_theme,
   modal,
};

static ANCHOR: OnceLock<Vec<u8>> = OnceLock::new();
static APP_ARG: AtomicUsize = AtomicUsize::new(4);
static OWN_ACCOUNT_ROW: AtomicBool = AtomicBool::new(false);
const MOST_ARGS: usize = 8;

pub struct Button {
   pub id:     u64,
   pub label:  String,
   pub icon:   Option<&'static str>,
   pub active: bool,
}

pub struct Progress {
   pub value: f32,
   pub start: String,
   pub end:   String,
}

pub struct Panel {
   pub id:       u64,
   pub image:    Option<String>,
   pub title:    String,
   pub subtitle: String,
   pub progress: Option<Progress>,
   pub buttons:  Vec<Button>,
}

static PANELS: Mutex<Vec<Panel>> = Mutex::new(Vec::new());

type RenderFn =
   unsafe extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize) -> usize;

static ORIG: OnceLock<RenderFn> = OnceLock::new();

type WrapFn = unsafe extern "C" fn(usize, *mut u8, usize) -> usize;

static WRAP: OnceLock<WrapFn> = OnceLock::new();
#[cfg(arm64_desktop)]
static WRAP_RETURN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

thread_local! {
   static IN_PANEL: Cell<bool> = const { Cell::new(false) };
   static PLACED: Cell<bool> = const { Cell::new(false) };
   static CARDS: RefCell<Vec<RawDiv>> = const { RefCell::new(Vec::new()) };
}

const ICON_REMS: f32 = 1.0;
const CURSOR_POINTING_HAND: u8 = 5;
const ALIGN_CENTER: u8 = 4;
const OVERFLOW_HIDDEN: u8 = 2;
const DISPLAY_NONE: u8 = 3;
const WHITE_SPACE_NOWRAP: u8 = 1;
const FRAME_PX: f32 = 16.0;
const COMPACT_FRAME_PX: f32 = 10.0;
const CARD_SIDE_PX: f32 = 14.0;
const BUTTON_RADIUS_PX: f32 = 999.0;
const WORD_PADDING_PX: f32 = 10.0;
const WORD_ALPHA: f32 = 0.1;
const HOVER_ALPHA: f32 = 0.22;
const TEXT_PX: f32 = 38.0;
const TITLE_LINE_PX: f32 = 20.0;
const SUBTITLE_LINE_PX: f32 = 18.0;
const GAP_PX: f32 = 4.0;
const PROGRESS_PX: f32 = 14.0;
const STRIP_PAD_PX: f32 = 10.0;
const BAR_PX: f32 = 4.0;
const TIME_GAP_PX: f32 = 6.0;
const BUTTONS_PX: f32 = 22.0;
const IMAGE_GAP_PX: f32 = 8.0;
const IMAGE_RADIUS_PX: f32 = 8.0;

fn height(panel: &Panel) -> f32 {
   let extra =
      |text: &str| f32::from(u16::try_from(text.matches('\n').count()).unwrap_or(u16::MAX));
   let text = if panel.subtitle.is_empty() && panel.image.is_none() {
      TITLE_LINE_PX
   } else {
      TEXT_PX
   };
   let frame = if panel.subtitle.is_empty() && panel.image.is_none() {
      COMPACT_FRAME_PX
   } else {
      FRAME_PX
   };
   let mut px = extra(&panel.subtitle).mul_add(
      SUBTITLE_LINE_PX,
      extra(&panel.title).mul_add(TITLE_LINE_PX, frame + text),
   );
   if panel.progress.is_some() {
      px += GAP_PX + PROGRESS_PX;
   }
   if !panel.buttons.is_empty() {
      px += GAP_PX + BUTTONS_PX;
   }
   px
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   if !crate::composer::buttons::ids_hooked() {
      log::warn!("user panel: Div::id is not hooked, plugin panels stay off");
      return;
   }
   if !crate::gpui::supports_push_any() {
      log::warn!("user panel: Div::child for elements was not found, plugin panels stay off");
      return;
   }
   let div_id = crate::modal::DIV_ID.load(Ordering::Acquire);
   if div_id == 0 {
      log::warn!("user panel: Div::id was not found, plugin panels stay off");
      return;
   }
   let found = match crate::located::get("user_panel::user_panels", || {
      phoenix_sigs::locate::user_panel::user_panels(ix, div_id)
   }) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("user panel: {err}, plugin panels stay off");
         return;
      },
   };
   if !(1..=MOST_ARGS).contains(&found.args) || found.anchor.is_empty() {
      log::warn!(
         "user panel: the render takes {} arguments with anchor {:?}, plugin panels stay off",
         found.args,
         found.anchor
      );
      return;
   }
   APP_ARG.store(found.args - 1, Ordering::Release);
   OWN_ACCOUNT_ROW.store(!found.account_pair, Ordering::Release);
   let _ = ANCHOR.set(found.anchor.clone().into_bytes());
   crate::front_account::install(ix, found.render, found.args);
   #[cfg(not(arm64_desktop))]
   let wrap = unsafe { image.hook_call(found.wrap, &[], wrap_detour as *const () as usize) };
   #[cfg(arm64_desktop)]
   let wrap =
      unsafe { image.hook_sret_entry(found.wrapper, wrap_detour as *const () as usize, Some(3)) };
   let wrap = match wrap {
      Ok(target) => target,
      Err(err) => {
         log::warn!("user panel: wrap call: {err}, plugin panels stay off");
         return;
      },
   };
   #[cfg(arm64_desktop)]
   WRAP_RETURN.store(found.wrap + 4, std::sync::atomic::Ordering::Release);
   let _ = WRAP.set(unsafe { std::mem::transmute::<usize, WrapFn>(wrap) });
   let Some(orig) = (unsafe {
      crate::hook_sret::<RenderFn>(
         image,
         found.render,
         detour as *const () as usize,
         "user panel",
      )
   }) else {
      return;
   };
   let _ = ORIG.set(orig);
   hook_slot(image, ix, found.render);
   log::info!(
      "user panel: hooked the render @ {:#x} ({} args, anchor {}, account buttons {})",
      found.render,
      found.args,
      found.anchor,
      if found.account_pair {
         "beside the mic"
      } else {
         "in their own row"
      }
   );
}

pub fn is_anchor(id: &[u8]) -> bool {
   ANCHOR.get().is_some_and(|anchor| anchor.as_slice() == id)
}

#[expect(
   clippy::too_many_arguments,
   reason = "the render takes up to eight arguments"
)]
unsafe extern "C" fn detour(
   a0: usize,
   a1: usize,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
) -> usize {
   let orig = *ORIG.get().expect("the detour only runs once ORIG is set");
   let args = [a0, a1, a2, a3, a4, a5, a6, a7];
   crate::front_account::observe(&args);
   let app = args
      .get(APP_ARG.load(Ordering::Acquire))
      .copied()
      .unwrap_or(0);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   unsafe {
      crate::redraw::capture_known(crate::redraw::Target::Panel, &args);
   }
   let outer = IN_PANEL.replace(true);
   let cards = CARDS.take();
   PLACED.set(false);
   let out = crate::gpui::with_app(ptr::with_exposed_provenance_mut(app), || unsafe {
      orig(a0, a1, a2, a3, a4, a5, a6, a7)
   });
   IN_PANEL.set(outer);
   if !CARDS.replace(cards).is_empty() {
      log::warn!("user panel: the render returned before its wrap call");
   }
   out
}

unsafe extern "C" fn wrap_detour(slot: usize, stack: *mut u8, rc: usize, ret: usize) -> usize {
   let wrap = *WRAP.get().expect("the detour only runs once WRAP is set");
   #[cfg(arm64_desktop)]
   let ours = ret == WRAP_RETURN.load(std::sync::atomic::Ordering::Acquire);
   #[cfg(not(arm64_desktop))]
   let ours = {
      let _ = ret;
      true
   };
   if ours && crate::sidebar::collapsed() && !stack.is_null() {
      unsafe {
         let mut div = stack.cast::<RawDiv>().read_unaligned();
         style_div(&mut div, |s| s.set(s.at.display, DISPLAY_NONE));
         stack.cast::<RawDiv>().write_unaligned(div);
      }
   }
   let mut cards = if ours { CARDS.take() } else { Vec::new() };
   if ours
      && SLOT.get().is_some()
      && IN_PANEL.get()
      && !PLACED.replace(true)
      && !crate::sidebar::collapsed()
   {
      cards = panic::catch_unwind(AssertUnwindSafe(panel_cards)).unwrap_or_default();
   }
   if !cards.is_empty() && !stack.is_null() {
      unsafe { above_account(stack, cards) };
   }
   unsafe { wrap(slot, stack, rc) }
}

#[expect(
   clippy::cast_ptr_alignment,
   reason = "a Div's children sit word-aligned in it"
)]
unsafe fn items<'a>(div: *mut u8) -> Option<&'a mut [crate::gpui::RawAnyElement]> {
   const INLINE: usize = 2;
   let layout = crate::gpui::layout()?;
   let children = unsafe { div.add(layout.div.children) };
   unsafe {
      let capacity = children.add(8 * 8).cast::<usize>().read_unaligned();
      Some(if capacity <= INLINE {
         std::slice::from_raw_parts_mut(children.cast::<crate::gpui::RawAnyElement>(), capacity)
      } else {
         let [heap, len] = children.cast::<[usize; 2]>().read_unaligned();
         std::slice::from_raw_parts_mut(
            ptr::with_exposed_provenance_mut::<crate::gpui::RawAnyElement>(heap),
            len,
         )
      })
   }
}

unsafe fn insert_before_last(div: *mut u8, cards: Vec<RawDiv>) {
   let Some(existing) = (unsafe { items(div) }).map(|all| all.len()) else {
      return;
   };
   let added = cards.len();
   let grown = cards
      .into_iter()
      .fold(unsafe { div.cast::<RawDiv>().read_unaligned() }, push_div);
   unsafe { div.cast::<RawDiv>().write_unaligned(grown) };
   if let Some(all) = unsafe { items(div) }
      && existing > 0
      && all.len() == existing + added
   {
      all[existing - 1..].rotate_right(added);
   }
}

unsafe fn above_account(stack: *mut u8, cards: Vec<RawDiv>) {
   unsafe { insert_before_last(stack, cards) };
}

type SlotFn =
   unsafe extern "C" fn(*mut u8, *const u8, usize, *mut crate::gpui::RawAnyElement, u8) -> *mut u8;

const EMPTY_SLOT: u64 = u64::MAX;

static SLOT: OnceLock<SlotFn> = OnceLock::new();

fn hook_slot(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>, render: usize) {
   let found = match crate::located::get("user_panel::voice_slot_always", || {
      phoenix_sigs::locate::voice_slot::voice_slot(ix, render)
   }) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("user panel: {err}, plugin panels sit above the panel");
         return;
      },
   };
   if let Some(original) = unsafe {
      crate::hook_call::<SlotFn>(
         image,
         found.slot,
         slot_detour as *const () as usize,
         "user panel slot",
      )
   } {
      let _ = SLOT.set(original);
      if let Some(gate) = found.gate {
         match unsafe { phoenix_sigs::locate::apply_all(image, &[gate], true) } {
            Ok(()) => log::info!("user panel: the voice slot stays open without a call"),
            Err(err) => {
               log::warn!("user panel: {err}, plugin panels sit above the panel without a call")
            },
         }
      }
      log::info!(
         "user panel: plugin panels sit in the voice slot @ {:#x}",
         found.slot
      );
   }
}

fn panel_cards() -> Vec<RawDiv> {
   let panels = PANELS.lock().unwrap_or_else(PoisonError::into_inner);
   let mut cards = panels
      .iter()
      .filter_map(|panel| card(panel, height(panel)))
      .collect::<Vec<_>>();
   drop(panels);
   if OWN_ACCOUNT_ROW.load(Ordering::Acquire) {
      cards.extend(account_strip());
   }
   cards
}

unsafe extern "C" fn slot_detour(
   out: *mut u8,
   name: *const u8,
   len: usize,
   element: *mut crate::gpui::RawAnyElement,
   kind: u8,
) -> *mut u8 {
   let original = *SLOT.get().expect("the detour only runs once SLOT is set");
   if !element.is_null() && IN_PANEL.get() && !crate::sidebar::collapsed() {
      PLACED.set(true);
      let _ = panic::catch_unwind(AssertUnwindSafe(|| unsafe { fill_slot(element) }));
   }
   if !element.is_null() && unsafe { element.cast::<usize>().read_unaligned() } == 0 {
      unsafe { out.cast::<u64>().write_unaligned(EMPTY_SLOT) };
      return out;
   }
   unsafe { original(out, name, len, element, kind) }
}

unsafe fn fill_slot(element: *mut crate::gpui::RawAnyElement) {
   let cards = panel_cards();
   if cards.is_empty() {
      return;
   }
   let Some(mut column) = v_stack(0.0) else {
      return;
   };
   style_div(&mut column, |s| {
      s.length(s.at.size[0], W_FULL);
      s.float(s.at.flex_shrink, 0.0);
   });
   let held = unsafe { element.cast::<usize>().read_unaligned() } != 0;
   if held && !crate::gpui::push_any(&mut column, unsafe { &mut *element }) {
      return;
   }
   let column = cards.into_iter().fold(column, push_div);
   if let Some(any) = crate::gpui::div_any(column) {
      unsafe { ptr::write(element, any) };
   }
}

pub fn hooked() -> bool {
   ORIG.get().is_some()
}

pub fn inside() -> bool {
   IN_PANEL.get()
}

static STAMPS: Mutex<Vec<(u64, f32, u64)>> = Mutex::new(Vec::new());
const TICK_MS: u64 = 500;
const MOST_AHEAD_MS: u64 = 1500;

fn playing(panel: &Panel) -> bool {
   panel.buttons.iter().any(|button| button.label == "Pause")
}

fn seconds(clock: &str) -> Option<u64> {
   clock.split(':').try_fold(0_u64, |total, part| {
      Some(total * 60 + part.trim().parse::<u64>().ok()?)
   })
}

fn shown_value(panel: &Panel, progress: &Progress) -> f32 {
   let value = progress.value.clamp(0.0, 1.0);
   if !playing(panel) {
      return value;
   }
   let Some(total) = seconds(&progress.end).filter(|&total| total > 0) else {
      return value;
   };
   let stamps = STAMPS.lock().unwrap_or_else(PoisonError::into_inner);
   let Some(&(_, at_value, at)) = stamps.iter().find(|(id, ..)| *id == panel.id) else {
      return value;
   };
   let ahead = crate::gpui::now_ms().saturating_sub(at).min(MOST_AHEAD_MS);
   #[expect(clippy::cast_precision_loss, reason = "milliseconds of a song")]
   let moved = ahead as f32 / (total * 1000) as f32;
   (at_value + moved).clamp(0.0, 1.0)
}

fn stamp(panel: &Panel) {
   let mut stamps = STAMPS.lock().unwrap_or_else(PoisonError::into_inner);
   stamps.retain(|(id, ..)| *id != panel.id);
   if let Some(progress) = &panel.progress {
      stamps.push((
         panel.id,
         progress.value.clamp(0.0, 1.0),
         crate::gpui::now_ms(),
      ));
   }
}

pub fn redraw() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::invalidate_or_fallback(&[crate::redraw::Target::Panel]);
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   crate::accessories::invalidate_discord_windows();
}

fn ensure_ticker() {
   static STARTED: AtomicBool = AtomicBool::new(false);
   if STARTED.swap(true, Ordering::AcqRel) {
      return;
   }
   let _ = std::thread::Builder::new()
      .name("velacord-panel-tick".to_owned())
      .spawn(|| {
         loop {
            std::thread::sleep(std::time::Duration::from_millis(TICK_MS));
            let moving = PANELS
               .lock()
               .unwrap_or_else(PoisonError::into_inner)
               .iter()
               .any(|panel| panel.progress.is_some() && playing(panel));
            if moving {
               redraw();
            }
         }
      });
}

pub fn set(panel: Panel) {
   stamp(&panel);
   if panel.progress.is_some() {
      ensure_ticker();
   }
   let mut panels = PANELS.lock().unwrap_or_else(PoisonError::into_inner);
   match panels.binary_search_by_key(&panel.id, |known| known.id) {
      Ok(at) => panels[at] = panel,
      Err(at) => panels.insert(at, panel),
   }
   drop(panels);
   redraw();
}

pub fn remove(ids: &[u64]) {
   let mut panels = PANELS.lock().unwrap_or_else(PoisonError::into_inner);
   let before = panels.len();
   panels.retain(|panel| !ids.contains(&panel.id));
   if panels.len() != before {
      drop(panels);
      redraw();
   }
}

pub fn join(_stack: *mut RawDiv) {
   if SLOT.get().is_some() {
      return;
   }
   let _ = panic::catch_unwind(AssertUnwindSafe(|| {
      let cards = panel_cards();
      CARDS.with_borrow_mut(|held| held.extend(cards));
   }));
}

fn account_strip() -> Option<RawDiv> {
   let row = crate::composer::buttons::account_row()?;
   let mut line = v_stack(0.0)?;
   style_div(&mut line, |s| {
      s.float(s.at.flex_shrink, 0.0);
   });
   let mut strip = h_row(0.0, false)?;
   style_div(&mut strip, |s| {
      s.float(s.at.flex_shrink, 0.0);
      s.set(s.at.align_items, ALIGN_CENTER);
      s.length(s.at.padding[1], gpui_px(STRIP_PAD_PX));
      s.length(s.at.padding[3], gpui_px(STRIP_PAD_PX));
   });
   modal::block_mouse(&mut strip);
   Some(push_div(line, push_div(strip, row)))
}

fn card(panel: &Panel, px: f32) -> Option<RawDiv> {
   let palette = mana_theme::velacord_palette();
   let line = mana_theme::color_to_hsla(palette.border, None);
   let icon = mana_theme::color_to_hsla(palette.icon, None);
   let accent = mana_theme::color_to_hsla(palette.accent, None);
   let muted = mana_theme::color_to_hsla(palette.text_muted, None);
   let mut card = v_stack(GAP_PX)?;
   style_div(&mut card, |s| {
      s.float(s.at.flex_shrink, 0.0);
      s.length(s.at.size[1], gpui_px(px));
      s.set(s.at.overflow_x, OVERFLOW_HIDDEN);
      s.set(s.at.white_space, WHITE_SPACE_NOWRAP);
      let tall = if panel.subtitle.is_empty() { 5.0 } else { 8.0 };
      s.length(s.at.padding[0], gpui_px(tall));
      s.length(s.at.padding[2], gpui_px(tall));
      s.length(s.at.padding[1], gpui_px(CARD_SIDE_PX));
      s.length(s.at.padding[3], gpui_px(CARD_SIDE_PX));
      s.length(s.at.size[0], W_FULL);
   });
   card = push_div(card, heading(panel)?);
   if let Some(progress) = &panel.progress {
      card = push_div(
         card,
         progress_bar(shown_value(panel, progress), progress, line, accent, muted)?,
      );
   }
   if !panel.buttons.is_empty() {
      let mut row = h_row(0.0, true)?;
      style_div(&mut row, |s| {
         s.length(s.at.size[0], W_FULL);
         s.set(s.at.align_items, ALIGN_CENTER);
      });
      for button in &panel.buttons {
         let color = if button.active { accent } else { icon };
         if let Some(cell) = button_cell(button, color, accent) {
            row = push_div(row, cell);
         }
      }
      card = push_div(card, row);
   }
   let mut outer = v_stack(0.0)?;
   style_div(&mut outer, |s| {
      s.float(s.at.flex_shrink, 0.0);
   });
   Some(push_div(outer, card))
}

fn heading(panel: &Panel) -> Option<RawDiv> {
   let text = if panel.subtitle.is_empty() && panel.image.is_none() {
      let mut line = raw_div()?;
      style_div(&mut line, |s| {
         s.length(s.at.font_size, gpui_px(13.0));
         s.length(s.at.line_height, gpui_px(TITLE_LINE_PX));
         s.set(s.at.white_space, WHITE_SPACE_NOWRAP);
      });
      push_any(&mut line, &mut str_to_any(&panel.title)?);
      line
   } else {
      text_block(&panel.title, &panel.subtitle)?
   };
   let Some(url) = &panel.image else {
      return Some(text);
   };
   let mut row = h_row(IMAGE_GAP_PX, false)?;
   style_div(&mut row, |s| s.length(s.at.size[0], W_FULL));
   if let Some(mut image) = image_any(url, TEXT_PX, TEXT_PX, IMAGE_RADIUS_PX) {
      let mut frame = raw_div()?;
      style_div(&mut frame, |s| {
         s.length(s.at.size[0], gpui_px(TEXT_PX));
         s.length(s.at.size[1], gpui_px(TEXT_PX));
         s.float(s.at.flex_shrink, 0.0);
         s.set(s.at.overflow_x, OVERFLOW_HIDDEN);
         s.lengths(&s.at.corner_radii, gpui_px(IMAGE_RADIUS_PX));
      });
      push_any(&mut frame, &mut image);
      row = push_div(row, frame);
   }
   Some(push_div(row, text))
}

fn progress_bar(
   value: f32,
   progress: &Progress,
   track: [f32; 4],
   fill: [f32; 4],
   muted: [f32; 4],
) -> Option<RawDiv> {
   let mut part = h_row(TIME_GAP_PX, false)?;
   style_div(&mut part, |s| {
      s.length(s.at.size[0], W_FULL);
      s.length(s.at.size[1], gpui_px(PROGRESS_PX));
      s.set(s.at.align_items, ALIGN_CENTER);
   });
   let time = |text: &str| -> Option<RawDiv> {
      let mut label = raw_div()?;
      style_div(&mut label, |s| {
         s.length(s.at.font_size, gpui_px(10.5));
         s.length(s.at.line_height, gpui_px(PROGRESS_PX));
         s.float(s.at.flex_shrink, 0.0);
         s.hsla(s.at.text_color, muted);
      });
      push_any(&mut label, &mut str_to_any(text)?);
      Some(label)
   };
   let mut bar = raw_div()?;
   style_div(&mut bar, |s| {
      s.length(s.at.size[0], W_FULL);
      s.float(s.at.flex_shrink, 1.0);
      s.length(s.at.size[1], gpui_px(BAR_PX));
      s.lengths(&s.at.corner_radii, gpui_px(BAR_PX / 2.0));
      s.solid_background([track[0], track[1], track[2], 0.45]);
   });
   let mut filled = raw_div()?;
   style_div(&mut filled, |s| {
      s.length(s.at.size[0], crate::gpui::fraction(value));
      s.length(s.at.size[1], gpui_px(BAR_PX));
      s.lengths(&s.at.corner_radii, gpui_px(BAR_PX / 2.0));
      s.solid_background(fill);
   });
   bar = push_div(bar, filled);
   part = push_div(part, time(&progress.start)?);
   part = push_div(part, bar);
   Some(push_div(part, time(&progress.end)?))
}

fn button_cell(button: &Button, color: [f32; 4], accent: [f32; 4]) -> Option<RawDiv> {
   let main = matches!(button.label.as_str(), "Play" | "Pause");
   let written = button.icon.is_none();
   let color = if main { [0.0, 0.0, 1.0, 1.0] } else { color };
   let mut cell = h_row(0.0, false)?;
   style_div(&mut cell, |s| {
      s.set(s.at.mouse_cursor, CURSOR_POINTING_HAND);
      s.set(s.at.align_items, ALIGN_CENTER);
      s.lengths(&s.at.padding, gpui_px(if main { 5.0 } else { 4.0 }));
      s.lengths(&s.at.corner_radii, gpui_px(BUTTON_RADIUS_PX));
      if main {
         s.solid_background(accent);
      } else if written {
         s.length(s.at.padding[1], gpui_px(WORD_PADDING_PX));
         s.length(s.at.padding[3], gpui_px(WORD_PADDING_PX));
         s.solid_background([color[0], color[1], color[2], WORD_ALPHA]);
      }
   });
   let hover = if main {
      [accent[0], accent[1], (accent[2] + 0.08).min(1.0), accent[3]]
   } else {
      [accent[0], accent[1], accent[2], HOVER_ALPHA]
   };
   crate::gpui::hover_background(
      &mut cell,
      &format!("velacord-panel-button-{}", button.id),
      hover,
   );
   if let Some(mut icon) = button
      .icon
      .and_then(|path| svg_any(path, gpui_rems(ICON_REMS), color))
   {
      push_any(&mut cell, &mut icon);
   } else {
      let mut label = raw_div()?;
      style_div(&mut label, |s| {
         s.length(s.at.font_size, gpui_px(13.0));
         s.length(s.at.line_height, gpui_px(18.0));
         s.hsla(s.at.text_color, color);
      });
      let mut text = str_to_any(&button.label)?;
      push_any(&mut label, &mut text);
      cell = push_div(cell, label);
   }
   modal::listen_mouse_down(&mut cell, button.id as *mut u8, &MOUSE_VTBL);
   Some(cell)
}

static MOUSE_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: noop_drop as *const c_void,
   size:          0,
   align:         1,
   call_once:     mouse_press as *const c_void,
   call_mut:      mouse_press as *const c_void,
   call:          mouse_press as *const c_void,
   extra:         ptr::null(),
};

const unsafe extern "C" fn noop_drop(_data: *mut u8) {}

unsafe fn mouse_press(
   data: *const u8,
   _event: *mut u8,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   _app: *mut u8,
) {
   let _ = panic::catch_unwind(|| {
      if phase == modal::PHASE_BUBBLE && modal::hovered(hitbox, window) {
         press(data as u64);
      }
   });
}

fn press(id: u64) {
   static WORKER: OnceLock<mpsc::Sender<u64>> = OnceLock::new();
   let worker = WORKER.get_or_init(|| {
      let (tx, rx) = mpsc::channel::<u64>();
      let _ = std::thread::Builder::new()
         .name("velacord-user-panel".to_owned())
         .spawn(move || {
            while let Ok(id) = rx.recv() {
               phoenix_runtime::wasm_button_pressed(id);
            }
         });
      tx
   });
   let _ = worker.send(id);
}
