use std::{
   cell::Cell,
   ffi::c_void,
   ptr,
   slice,
   sync::{
      LazyLock,
      Mutex,
      MutexGuard,
      atomic::Ordering,
      mpsc,
   },
   thread,
};

use phoenix_hook::image::Image;
use phoenix_runtime::wasm::ui;
use phoenix_sigs::locate::composer::{
   composer_buttons,
   composer_emoji,
};

use super::{
   input,
   tooltip,
};
use crate::{
   arrange,
   detour::{
      self,
      Original,
   },
   gpui::{
      BtnSize,
      ButtonKind,
      ClosureTable,
      RawDiv,
      RawElement,
      W_FULL,
      argb_to_hsla,
      build_raw_button,
      div_any,
      flex,
      gpui_px,
      gpui_rems,
      h_row,
      push_any,
      push_div,
      push_raw_button,
      raw_div,
      str_to_any,
      style_div,
      svg_any,
      write_any,
   },
   located::{
      self,
      LazyMap,
   },
   mana_theme,
   modal,
   switches::locked,
   user_panel,
};

type RenderFn = unsafe extern "C" fn(usize, usize, usize, usize, usize) -> RawElement;
type DivIdFn = unsafe extern "C" fn(*mut RawDiv, *mut RawDiv, *const u8, usize) -> *mut RawDiv;

const DISPLAY_NONE: u8 = 3;
const ALIGN_CENTER: u8 = 4;
const CURSOR_POINTING_HAND: u8 = 5;
pub const ICON_REMS: f32 = 1.25;
const BESIDE_EMOJI_REMS: f32 = 0.875;

#[derive(PartialEq, Eq)]
pub struct Button {
   pub id:         u64,
   pub icon:       Option<&'static str>,
   pub background: Option<u32>,
   pub tint:       Option<u32>,
   pub label:      String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
   Composer,
   Account,
}

struct Look {
   name:     &'static str,
   between:  f32,
   padding:  f32,
   edge:     usize,
   edge_gap: f32,
}

impl Place {
   const BOTH: [Self; 2] = [Self::Composer, Self::Account];

   fn buttons(self) -> MutexGuard<'static, Vec<Button>> {
      static LISTS: [Mutex<Vec<Button>>; 2] = [const { Mutex::new(Vec::new()) }; 2];
      locked(&LISTS[self as usize])
   }

   fn redraw(self) {
      match self {
         Self::Composer => redraw_composers(),
         Self::Account => user_panel::redraw(),
      }
   }

   const fn look(self) -> Look {
      match self {
         Self::Composer => {
            Look {
               name:     "velacord-composer",
               between:  1.25,
               padding:  0.0,
               edge:     3,
               edge_gap: 0.375,
            }
         },
         Self::Account => {
            Look {
               name:     "velacord-account",
               between:  0.5,
               padding:  0.375,
               edge:     1,
               edge_gap: 0.5,
            }
         },
      }
   }

   fn row(self) -> Option<RawDiv> {
      let buttons = self.buttons();
      if buttons.is_empty() {
         return None;
      }
      let look = self.look();
      let mut row = h_row(0.0, false)?;
      style_div(&mut row, |s| {
         s.lengths(&s.at.flex.gap, gpui_rems(look.between));
         s.length(s.at.padding[look.edge], gpui_rems(look.edge_gap));
      });
      for button in buttons.iter() {
         let Some(cell) = button.cell(look.padding) else {
            continue;
         };
         match tooltip::wrap(cell, &button.named(look.name), &button.label) {
            Ok(mut wrapped) => {
               push_any(&mut row, &mut wrapped);
            },
            Err(cell) => row = push_div(row, cell),
         }
      }
      drop(buttons);
      Some(row)
   }
}

pub(super) fn redraw_composers() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::invalidate_composers_or_fallback();
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   crate::accessories::invalidate_discord_windows();
}

pub fn set(place: Place, button: Button) {
   let mut buttons = place.buttons();
   match buttons.iter_mut().find(|known| known.id == button.id) {
      Some(known) if *known == button => return,
      Some(known) => *known = button,
      None => buttons.push(button),
   }
   drop(buttons);
   place.redraw();
}

pub fn remove(ids: &[u64]) {
   for place in Place::BOTH {
      let mut buttons = place.buttons();
      let before = buttons.len();
      buttons.retain(|button| !ids.contains(&button.id));
      let removed = buttons.len() < before;
      drop(buttons);
      if removed {
         place.redraw();
      }
   }
}

static BAR: Original<RenderFn> = Original::new();
static EMOJI: Original<RenderFn> = Original::new();
static DIV_ID: Original<DivIdFn> = Original::new();

thread_local! {
   static IN_BAR: Cell<bool> = const { Cell::new(false) };
}

pub fn hooked() -> bool {
   BAR.is_hooked()
}

pub fn ids_hooked() -> bool {
   DIV_ID.is_hooked()
}

pub fn account_hooked() -> bool {
   ids_hooked() && user_panel::hooked()
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let bar = match located::get("composer::composer_buttons", || composer_buttons(ix)) {
      Ok(bar) => bar,
      Err(err) => return log::warn!("composer buttons: {err}, plugin buttons stay off"),
   };
   if !unsafe { BAR.at_entry(image, bar, draw_bar, "composer buttons: hook failed") } {
      return;
   }
   log::info!("composer buttons: hooked the button row @ {bar:#x}");
   match located::get("composer::composer_emoji", || composer_emoji(ix, bar)) {
      Ok(None) => {},
      Ok(Some(emoji)) => {
         let what = "composer buttons: emoji button hook failed";
         if unsafe { EMOJI.at_entry(image, emoji, draw_emoji, what) } {
            log::info!("composer buttons: hooked the emoji button @ {emoji:#x}");
         }
      },
      Err(err) => log::warn!("composer buttons: {err}, plugin buttons stay off"),
   }
   let div_id = modal::DIV_ID.load(Ordering::Acquire);
   let what = "composer buttons: Div::id hook failed";
   if div_id != 0 && unsafe { DIV_ID.at_builder(image, div_id, name_div, what) } {
      input::install(image, ix);
   }
   tooltip::install(ix);
}

fn in_bar<T>(draw: impl FnOnce() -> T) -> T {
   let outer = IN_BAR.replace(true);
   let drawn = draw();
   IN_BAR.set(outer);
   drawn
}

unsafe extern "C" fn draw_emoji(a: usize, b: usize, c: usize, d: usize, e: usize) -> RawElement {
   in_bar(|| unsafe { (EMOJI.function())(a, b, c, d, e) })
}

unsafe extern "C" fn draw_bar(
   pane: usize,
   channel: usize,
   c: usize,
   window: usize,
   cx: usize,
) -> RawElement {
   let draw = || in_bar(|| unsafe { (BAR.function())(pane, channel, c, window, cx) });
   #[cfg(any(x86_desktop, target_os = "macos"))]
   let draw = || unsafe { super::view::drawing([pane, channel, c, window, cx], draw) };
   let (mut bar, seen) = input::watch(draw);
   if seen.field && input::bar_draws_field() {
      unsafe { input::apply(pane, channel, window, cx, seen.list) };
   }
   if !ids_hooked() {
      guarded(|| put_beside(&mut bar));
   }
   bar
}

fn guarded(draw: impl FnOnce()) {
   if detour::guarded(draw).is_none() {
      log::error!("composer buttons: the buttons are not drawn");
   }
}

unsafe extern "C" fn name_div(
   made: *mut RawDiv,
   from: *mut RawDiv,
   letters: *const u8,
   len: usize,
) -> *mut RawDiv {
   let named = unsafe { (DIV_ID.function())(made, from, letters, len) };
   if let Some(div) = unsafe { named.as_mut() }
      && !letters.is_null()
   {
      div_named(div, unsafe { slice::from_raw_parts(letters, len) });
   }
   named
}

fn div_named(div: &mut RawDiv, id: &[u8]) {
   if super::row_hidden(id) {
      style_div(div, |s| s.set(s.at.display, DISPLAY_NONE));
   }
   arrange::dress(div, id);
   let (in_bar, in_panel) = (IN_BAR.get(), user_panel::inside());
   if in_bar || input::in_field() {
      match id {
         b"composer-field" => input::saw(|seen| seen.field = true),
         b"autocomplete-listbox" => input::saw(|seen| seen.list = true),
         _ => {},
      }
   }
   match id {
      b"emoji-tooltip" if in_bar => guarded(|| join_emoji(div)),
      _ if in_panel && user_panel::is_anchor(id) => user_panel::join(),
      b"account-input-pair" if in_panel => guarded(|| join_account(div)),
      _ => {},
   }
}

fn join_emoji(emoji: &mut RawDiv) {
   let Some(ours) = Place::Composer.row() else {
      return;
   };
   let Some(mut both) = flex(unsafe { ptr::read(emoji) }) else {
      return;
   };
   style_div(&mut both, |s| {
      s.lengths(&s.at.flex.gap, gpui_rems(BESIDE_EMOJI_REMS));
      s.set(s.at.flex.align, ALIGN_CENTER);
   });
   unsafe { ptr::write(emoji, push_div(both, ours)) };
}

fn join_account(pair: &mut RawDiv) {
   if let Some(ours) = account_row() {
      unsafe { ptr::write(pair, push_div(ptr::read(pair), ours)) };
   }
}

pub fn account_row() -> Option<RawDiv> {
   Place::Account.row()
}

fn put_beside(bar: &mut RawElement) {
   let buttons = Place::Composer.buttons();
   if buttons.is_empty() {
      return;
   }
   let Some(mut row) = h_row(4.0, false) else {
      return;
   };
   let built = buttons.iter().filter_map(Button::plain);
   row = built.fold(row, push_raw_button);
   drop(buttons);
   let Some(mut rest) = raw_div() else {
      return;
   };
   style_div(&mut row, |s| s.length(s.at.size[0], W_FULL));
   style_div(&mut rest, |s| {
      s.length(s.at.size[0], W_FULL);
      s.length(s.at.min_size[0], gpui_px(0.0));
      s.float(s.at.flex.shrink, 1.0);
   });
   if push_any(&mut rest, bar) {
      write_any(push_div(row, rest), bar);
   }
}

pub fn with_tooltip(cell: RawDiv, id: &str, tip: &str) -> Option<RawElement> {
   tooltip::wrap(cell, id, tip).ok()
}

pub fn element(button: &Button) -> Option<RawElement> {
   let id = button.named("velacord-gif");
   tooltip::wrap(button.cell(0.0)?, &id, &button.label).map_or_else(div_any, Some)
}

impl Button {
   fn named(&self, place: &str) -> String {
      format!("{place}-{}", self.id)
   }

   fn color(&self) -> [f32; 4] {
      self.tint.map_or_else(
         || mana_theme::color_to_hsla(mana_theme::velacord_palette().icon, None),
         argb_to_hsla,
      )
   }

   fn cell(&self, padding: f32) -> Option<RawDiv> {
      let mut cell = h_row(0.0, false)?;
      style_div(&mut cell, |s| {
         s.set(s.at.cursor, CURSOR_POINTING_HAND);
         if padding > 0.0 {
            s.lengths(&s.at.padding, gpui_rems(padding));
         }
         if let Some(color) = self.background {
            s.solid_background(argb_to_hsla(color));
            s.lengths(&s.at.border.corners, gpui_rems(0.5));
         }
      });
      let icon = self
         .icon
         .and_then(|path| svg_any(path, gpui_rems(ICON_REMS), self.color()));
      match icon {
         Some(mut icon) => {
            push_any(&mut cell, &mut icon);
         },
         None => cell = push_div(cell, self.words()?),
      }
      modal::listen_mouse_down(
         &mut cell,
         ptr::without_provenance_mut(self.id as usize),
         &MOUSE_DOWN,
      );
      Some(cell)
   }

   fn words(&self) -> Option<RawDiv> {
      let mut words = raw_div()?;
      style_div(&mut words, |s| {
         s.length(s.at.text.size, gpui_px(13.0));
         s.length(s.at.text.line_height, gpui_px(18.0));
         s.hsla(s.at.text.color, self.color());
      });
      push_any(&mut words, &mut str_to_any(&self.label)?);
      Some(words)
   }

   fn plain(&self) -> Option<crate::gpui::RawButton> {
      let variant = match self.tint {
         Some(_) => ButtonKind::Primary,
         None => ButtonKind::Secondary,
      };
      build_raw_button(
         &self.named("velacord-composer"),
         &self.label,
         variant,
         BtnSize::Small,
         &raw const PRESSED,
         self.id,
      )
   }
}

static MOUSE_DOWN: ClosureTable = ClosureTable::zst(mouse_down as *const c_void);
static PRESSED: ClosureTable = ClosureTable::for_u64(pressed as *const c_void);

unsafe fn mouse_down(
   button: *const u8,
   _event: *mut u8,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
   _app: *mut u8,
) {
   guarded(|| {
      if phase != modal::PHASE_BUBBLE || !modal::hovered(hit_area, window) {
         return;
      }
      let id = button.addr() as u64;
      #[cfg(any(x86_desktop, target_os = "macos"))]
      if crate::gif_picker::holds(id) {
         crate::gpui_shortcuts::press_after_input(b"g");
      }
      report(id);
   });
}

unsafe extern "C" fn pressed(
   button: *const u64,
   _event: *const c_void,
   _window: *mut c_void,
   _app: *mut c_void,
) {
   if let Some(&id) = unsafe { button.as_ref() } {
      report(id);
   }
}

fn report(id: u64) {
   static PRESSES: LazyLock<Option<mpsc::Sender<u64>>> = LazyLock::new(|| {
      let (presses, queue) = mpsc::channel();
      let started = thread::Builder::new()
         .name("velacord-composer".to_owned())
         .spawn(move || queue.into_iter().for_each(ui::pressed));
      match started {
         Ok(_) => Some(presses),
         Err(err) => {
            log::error!("composer buttons: {err}, presses go nowhere");
            None
         },
      }
   });
   if let Some(presses) = &*PRESSES
      && presses.send(id).is_err()
   {
      log::error!("composer buttons: nobody takes the press of button {id}");
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn button(id: u64, label: &str) -> Button {
      Button {
         id,
         label: label.to_owned(),
         tint: None,
         background: None,
         icon: None,
      }
   }

   #[test]
   fn a_button_is_replaced_by_its_id_and_leaves_every_place() {
      let labels = |place: Place| {
         let buttons = place.buttons();
         let labels = buttons.iter().map(|button| button.label.clone());
         labels.collect::<Vec<_>>()
      };
      set(Place::Composer, button(1, "one"));
      set(Place::Composer, button(2, "two"));
      set(Place::Composer, button(1, "uno"));
      set(Place::Account, button(3, "three"));
      assert_eq!(labels(Place::Composer), ["uno", "two"]);
      assert_eq!(labels(Place::Account), ["three"]);
      remove(&[1, 3]);
      assert_eq!(labels(Place::Composer), ["two"]);
      assert!(labels(Place::Account).is_empty());
      remove(&[2]);
   }

   #[test]
   fn drawing_the_bar_ends_with_the_bar() {
      assert!(!IN_BAR.get());
      in_bar(|| {
         in_bar(|| assert!(IN_BAR.get()));
         assert!(IN_BAR.get());
      });
      assert!(!IN_BAR.get());
   }
}
