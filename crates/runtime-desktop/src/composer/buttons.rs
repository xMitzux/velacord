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
};

use phoenix_hook::image::Image;
use phoenix_runtime::wasm::ui;
use phoenix_sigs::locate::composer::{
   buttons_of_composer,
   emoji_button,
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
      BareBox,
      ButtonHeight,
      ButtonKind,
      ClosureTable,
      FULL_WIDTH,
      RawElement,
      append_any,
      append_bare_button,
      append_box,
      argb_as_hsla,
      bare_box,
      box_as_any,
      dress_box,
      flex,
      gpui_rems,
      line_up,
      make_bare_button,
      store_any,
      svg_as_any,
      words_as_any,
   },
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
   mana_theme,
   modal,
   switches::locked,
   threads,
   user_panel,
};

type RenderCall = unsafe extern "C" fn(usize, usize, usize, usize, usize) -> RawElement;
type DivIdCall = unsafe extern "C" fn(*mut BareBox, *mut BareBox, *const u8, usize) -> *mut BareBox;

const HIDDEN_DISPLAY: u8 = 3;
const CENTERED_ITEMS: u8 = 4;
pub const ICON_IN_REMS: f32 = 1.25;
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

   fn row(self) -> Option<BareBox> {
      let buttons = self.buttons();
      if buttons.is_empty() {
         return None;
      }
      let look = self.look();
      let mut row = line_up(0.0, false)?;
      dress_box(&mut row, |s| {
         s.lengths(&s.at.flex.gap, gpui_rems(look.between));
         s.length(s.at.padding[look.edge], gpui_rems(look.edge_gap));
      });
      for button in buttons.iter() {
         let Some(cell) = button.cell(look.padding) else {
            continue;
         };
         match tooltip::wrap(cell, &button.named(look.name), &button.label) {
            Ok(mut wrapped) => {
               append_any(&mut row, &mut wrapped);
            },
            Err(cell) => row = append_box(row, cell),
         }
      }
      drop(buttons);
      Some(row)
   }
}

pub(super) fn redraw_composers() {
   crate::redraw::invalidate_composers_or_fallback();
}

pub fn set(place: Place, button: Button) {
   let mut buttons = place.buttons();
   let known = buttons.iter().position(|known| known.id == button.id);
   let at = known.unwrap_or(buttons.len());
   if buttons.get(at) == Some(&button) {
      return;
   }
   let after = buttons.len().min(at + 1);
   drop(buttons.splice(at..after, [button]));
   drop(buttons);
   place.redraw();
}

pub fn remove(ids: &[u64]) {
   for place in Place::BOTH {
      let gone = place
         .buttons()
         .extract_if(.., |button| ids.contains(&button.id))
         .count();
      if gone > 0 {
         place.redraw();
      }
   }
}

static BAR: Original<RenderCall> = Original::new();
static EMOJI: Original<RenderCall> = Original::new();
static BOX_NAME_CALL: Original<DivIdCall> = Original::new();

thread_local! {
   static INSIDE_BAR: Cell<bool> = const { Cell::new(false) };
}

pub fn hooked() -> bool {
   BAR.is_hooked()
}

pub fn watches_ids() -> bool {
   BOX_NAME_CALL.is_hooked()
}

pub fn watches_account() -> bool {
   watches_ids() && user_panel::hooked()
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   const WHAT: [&str; 2] = ["composer buttons", "no buttons from plugins"];
   let bar = located::get("composer::buttons_of_composer", || buttons_of_composer(ix));
   let Some(bar) = bar.or_warn(WHAT[0], WHAT[1]) else {
      return;
   };
   if !unsafe {
      BAR.at_entry(
         image,
         bar,
         draw_bar,
         "message box: can't follow its buttons",
      )
   } {
      return;
   }
   log::info!("message box: following its buttons at {bar:#x}");
   let emoji = located::get("composer::emoji_button", || emoji_button(ix, bar));
   if let Some(emoji) = emoji.or_warn(WHAT[0], WHAT[1]).flatten() {
      let what = "message box: can't follow the emoji button";
      if unsafe { EMOJI.at_entry(image, emoji, draw_emoji, what) } {
         log::info!("message box: following the emoji button at {emoji:#x}");
      }
   }
   let box_name_call = modal::BOX_NAME_CALL.load(Ordering::Acquire);
   let what = "message box: can't follow Div::id";
   if box_name_call != 0
      && unsafe { BOX_NAME_CALL.at_builder(image, box_name_call, name_div, what) }
   {
      input::install(image, ix);
   }
   tooltip::install(ix);
}

fn inside_bar<T>(draw: impl FnOnce() -> T) -> T {
   let outer = INSIDE_BAR.replace(true);
   let drawn = draw();
   INSIDE_BAR.set(outer);
   drawn
}

unsafe extern "C" fn draw_emoji(a: usize, b: usize, c: usize, d: usize, e: usize) -> RawElement {
   inside_bar(|| unsafe { (EMOJI.function())(a, b, c, d, e) })
}

unsafe extern "C" fn draw_bar(
   pane: usize,
   channel: usize,
   c: usize,
   window: usize,
   cx: usize,
) -> RawElement {
   let draw = || inside_bar(|| unsafe { (BAR.function())(pane, channel, c, window, cx) });
   #[cfg(any(x86_desktop, target_os = "macos"))]
   let draw = || unsafe { super::view::drawing([pane, channel, c, window, cx], draw) };
   let (mut bar, seen) = input::watch(draw);
   if seen.field && input::field_comes_from_bar() {
      unsafe { input::apply(pane, channel, window, cx, seen.list) };
   }
   if !watches_ids() {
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
   made: *mut BareBox,
   from: *mut BareBox,
   letters: *const u8,
   len: usize,
) -> *mut BareBox {
   let named = unsafe { (BOX_NAME_CALL.function())(made, from, letters, len) };
   if let Some(div) = unsafe { named.as_mut() }
      && !letters.is_null()
   {
      div_named(div, unsafe { slice::from_raw_parts(letters, len) });
   }
   named
}

fn div_named(div: &mut BareBox, id: &[u8]) {
   if super::is_row_gone(id) {
      dress_box(div, |s| s.set(s.at.display, HIDDEN_DISPLAY));
   }
   arrange::dress(div, id);
   let (inside_bar, in_panel) = (INSIDE_BAR.get(), user_panel::inside());
   if inside_bar || input::inside_field() {
      match id {
         b"composer-field" => input::saw(|seen| seen.field = true),
         b"autocomplete-listbox" => input::saw(|seen| seen.list = true),
         _ => {},
      }
   }
   match id {
      b"emoji-tooltip" if inside_bar => guarded(|| join_emoji(div)),
      _ if in_panel && user_panel::marks_the_spot(id) => user_panel::join(),
      b"account-input-pair" if in_panel => guarded(|| attach_account(div)),
      _ => {},
   }
}

fn join_emoji(emoji: &mut BareBox) {
   let Some(ours) = Place::Composer.row() else {
      return;
   };
   let Some(mut both) = flex(unsafe { ptr::read(emoji) }) else {
      return;
   };
   dress_box(&mut both, |s| {
      s.lengths(&s.at.flex.gap, gpui_rems(BESIDE_EMOJI_REMS));
      s.set(s.at.flex.align, CENTERED_ITEMS);
   });
   unsafe { ptr::write(emoji, append_box(both, ours)) };
}

fn attach_account(pair: &mut BareBox) {
   if let Some(ours) = account_row() {
      unsafe { ptr::write(pair, append_box(ptr::read(pair), ours)) };
   }
}

pub fn account_row() -> Option<BareBox> {
   Place::Account.row()
}

fn put_beside(bar: &mut RawElement) {
   let buttons = Place::Composer.buttons();
   if buttons.is_empty() {
      return;
   }
   let plain: Vec<_> = buttons.iter().filter_map(Button::plain).collect();
   drop(buttons);
   if let (Some(row), Some(rest)) = (line_up(4.0, false), bare_box()) {
      let mut rest = rest.styled(|s| {
         s.wide(FULL_WIDTH);
         s.shrinks_to_nothing();
      });
      if append_any(&mut rest, bar) {
         let row = plain.into_iter().fold(row, append_bare_button);
         store_any(row.styled(|s| s.wide(FULL_WIDTH)).with(rest), bar);
      }
   }
}

pub fn add_tooltip(cell: BareBox, id: &str, tip: &str) -> Option<RawElement> {
   tooltip::wrap(cell, id, tip).ok()
}

pub fn element(button: &Button) -> Option<RawElement> {
   let id = button.named("velacord-gif");
   tooltip::wrap(button.cell(0.0)?, &id, &button.label).map_or_else(box_as_any, Some)
}

impl Button {
   fn named(&self, place: &str) -> String {
      format!("{place}-{}", self.id)
   }

   fn color(&self) -> [f32; 4] {
      self.tint.map_or_else(
         || mana_theme::color_as_hsla(mana_theme::velacord_palette().icon),
         argb_as_hsla,
      )
   }

   fn cell(&self, padding: f32) -> Option<BareBox> {
      let mut cell = line_up(0.0, false)?.styled(|s| {
         s.pointer();
         if padding > 0.0 {
            s.lengths(&s.at.padding, gpui_rems(padding));
         }
         if let Some(color) = self.background {
            s.plain_ground(argb_as_hsla(color));
            s.lengths(&s.at.border.corners, gpui_rems(0.5));
         }
      });
      let icon = self
         .icon
         .and_then(|path| svg_as_any(path, gpui_rems(ICON_IN_REMS), self.color()));
      match icon {
         Some(mut icon) => {
            append_any(&mut cell, &mut icon);
         },
         None => cell = append_box(cell, self.words()?),
      }
      modal::on_mouse_press(
         &mut cell,
         ptr::without_provenance_mut(self.id as usize),
         &MOUSE_DOWN,
      );
      Some(cell)
   }

   fn words(&self) -> Option<BareBox> {
      let words = bare_box()?.styled(|s| s.letters([13.0, 18.0], self.color()));
      words.holding(words_as_any(&self.label)?)
   }

   fn plain(&self) -> Option<crate::gpui::BareButton> {
      let kind = if self.tint.is_some() {
         ButtonKind::Primary
      } else {
         ButtonKind::Secondary
      };
      make_bare_button(
         &self.named("velacord-composer"),
         &self.label,
         kind,
         ButtonHeight::Small,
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
      if phase != modal::BUBBLING || !modal::hovered(hit_area, window) {
         return;
      }
      let id = button.addr() as u64;
      #[cfg(any(x86_desktop, target_os = "macos"))]
      if crate::gif_picker::holds(id) {
         crate::window_keys::replay_press(b"g");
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
      threads::queue("velacord-composer", ui::pressed)
         .inspect_err(|err| log::error!("composer buttons: {err}, presses go nowhere"))
         .ok()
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
      assert!(!INSIDE_BAR.get());
      inside_bar(|| {
         inside_bar(|| assert!(INSIDE_BAR.get()));
         assert!(INSIDE_BAR.get());
      });
      assert!(!INSIDE_BAR.get());
   }
}
