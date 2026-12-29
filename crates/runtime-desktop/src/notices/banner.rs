use std::{
   ffi::c_void,
   time::Instant,
};

use phoenix_runtime::display::display_name;

use super::{
   BOARD,
   Held,
   Notice,
   NoticeButton,
   STARTED,
   dismiss,
   press,
};
use crate::{
   brand,
   detour::guarded,
   gpui::{
      self,
      BtnSize,
      ButtonKind,
      ClosureTable,
      RawDiv,
      Style,
      argb_to_hsla,
      gpui_px,
   },
   mana_theme::{
      color_to_argb,
      color_to_hsla,
      velacord_palette,
   },
   modal,
   presses::{
      self,
      OnPress,
   },
   shape::{
      ABSOLUTE,
      ALIGN_CENTER,
      ALIGN_START,
      BOTTOM,
      LEFT,
      POINTING_HAND,
      RIGHT,
      TALL,
      TOP,
      WIDE,
      around,
      holding,
      styled,
   },
   switches::locked,
};

const BRAND: u32 = 0xFF7C_5CF6;

const JUSTIFY_CENTER: u8 = 3;

fn on_the_right(child: RawDiv) -> Option<RawDiv> {
   let row = gpui::h_row(0.0, true)?;
   Some(holding(row, [gpui::raw_div()?, child]))
}

fn can_shrink(style: &Style) {
   style.length(style.at.min_size[WIDE], gpui_px(0.0));
   style.float(style.at.flex.shrink, 1.0);
}

fn background() -> [f32; 4] {
   color_to_hsla(velacord_palette().code_back, Some(0.98))
}

fn quiet() -> u32 {
   color_to_argb(velacord_palette().quiet_text)
}

fn text(text: &str, color: u32, size: f32, weight: Option<f32>) -> Option<RawDiv> {
   const LINE_GAP: f32 = 5.0;

   let words = styled(gpui::raw_div()?, |style| {
      style.length(style.at.text.size, gpui_px(size));
      style.length(style.at.text.line_height, gpui_px(size + LINE_GAP));
      style.hsla(style.at.text.color, argb_to_hsla(color));
      if let Some((place, weight)) = style.at.text.weight.zip(weight) {
         style.float(place, weight);
      }
   });
   around(words, gpui::str_to_any(text)?)
}

fn logo() -> Option<RawDiv> {
   const SIZE: f32 = 18.0;
   const LETTER: u32 = 0xFFB7_9CFF;
   const TILE: u32 = 0xFF1C_1936;

   if let Some(mark) = brand::mark(SIZE) {
      return Some(mark);
   }
   let letter = styled(text("V", LETTER, 11.0, Some(800.0))?, |style| {
      style.length(style.at.text.line_height, gpui_px(SIZE));
   });
   let tile = styled(gpui::h_row(0.0, false)?, |style| {
      style.length(style.at.size[WIDE], gpui_px(SIZE));
      style.length(style.at.size[TALL], gpui_px(SIZE));
      style.lengths(&style.at.border.corners, gpui_px(5.0));
      style.lengths(&style.at.border.widths, gpui_px(1.0));
      style.hsla(style.at.border.color, argb_to_hsla(BRAND));
      style.solid_background(argb_to_hsla(TILE));
      style.set(style.at.flex.align, ALIGN_CENTER);
      style.set(style.at.flex.justify, JUSTIFY_CENTER);
   });
   Some(gpui::push_div(tile, letter))
}

fn name_of(source: &str) -> String {
   const OURS: &str = "Velacord";

   if source.eq_ignore_ascii_case(OURS) {
      return OURS.into();
   }
   display_name(source)
}

fn header(source: &str, id: u64) -> Option<RawDiv> {
   let name = text(&name_of(source), quiet(), 12.0, Some(600.0))?;
   let sender = holding(gpui::h_row(8.0, false)?, [logo()?, name]);
   Some(holding(gpui::h_row(8.0, true)?, [sender, cross(id)?]))
}

struct Cross;

impl OnPress for Cross {
   fn press(held: u64) {
      dismiss(held);
   }
}

fn cross(id: u64) -> Option<RawDiv> {
   let mut cross = styled(text("\u{d7}", quiet(), 20.0, None)?, |style| {
      let sides = [style.at.padding[RIGHT], style.at.padding[LEFT]];
      style.lengths(&sides, gpui_px(4.0));
      style.set(style.at.cursor, POINTING_HAND);
   });
   presses::listen::<Cross>(&mut cross, id).then_some(cross)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pressed {
   id:     u64,
   action: usize,
}

impl Pressed {
   const BITS: u32 = 8;
   const MOST: usize = 1 << Self::BITS;

   const fn packed(self) -> u64 {
      self.id << Self::BITS | self.action as u64
   }

   const fn of(packed: u64) -> Self {
      Self {
         id:     packed >> Self::BITS,
         action: packed as usize % Self::MOST,
      }
   }
}

fn buttons(slot: usize, id: u64, actions: &[NoticeButton]) -> Option<RawDiv> {
   static PRESS: ClosureTable = ClosureTable::for_u64(on_button as *const c_void);

   let actions = actions.iter().take(Pressed::MOST).enumerate();
   let buttons = actions.filter_map(|(action, NoticeButton { label, primary, .. })| {
      let look = if *primary {
         ButtonKind::Primary
      } else {
         ButtonKind::Secondary
      };
      gpui::build_raw_button(
         &format!("velacord-notice-{slot}-action-{action}"),
         label,
         look,
         BtnSize::Small,
         &raw const PRESS,
         Pressed { id, action }.packed(),
      )
   });
   on_the_right(buttons.fold(gpui::h_row(8.0, false)?, gpui::push_raw_button))
}

unsafe extern "C" fn on_button(
   packed: *const u64,
   _: *const c_void,
   _: *mut c_void,
   _: *mut c_void,
) {
   if packed.is_null() {
      return;
   }
   let Pressed { id, action } = Pressed::of(unsafe { packed.read() });
   if guarded(|| press(id, action)).is_none() {
      log::error!("notices: a button panicked");
   }
}

fn words(notice: &Notice) -> Option<RawDiv> {
   const PICTURE: f32 = 40.0;
   const CORNERS: f32 = 10.0;

   let body = notice.body.as_deref().unwrap_or_default();
   let words = styled(gpui::raw_div()?, can_shrink);
   let mut content = holding(words, [gpui::text_block(&notice.title, body)?]);
   let picture = notice.picture.as_ref().and_then(|picture| {
      let corners = if picture.round {
         PICTURE / 2.0
      } else {
         CORNERS
      };
      gpui::image_any(&picture.url, PICTURE, PICTURE, corners)
   });
   if let Some(mut picture) = picture {
      let mut beside = styled(gpui::h_row(12.0, false)?, |style| {
         style.set(style.at.flex.align, ALIGN_START);
         can_shrink(style);
      });
      gpui::push_any(&mut beside, &mut picture);
      content = gpui::push_div(beside, content);
   }
   let row = styled(gpui::h_row(8.0, true)?, |style| {
      style.set(style.at.flex.align, ALIGN_START);
   });
   Some(gpui::push_div(row, content))
}

fn bar(left: f32, color: [f32; 4]) -> Option<RawDiv> {
   let bar = styled(gpui::raw_div()?, |style| {
      style.length(style.at.size[WIDE], gpui::share_done(left));
      style.length(style.at.size[TALL], gpui_px(3.0));
      style.lengths(&style.at.border.corners, gpui_px(2.0));
      style.solid_background(color);
   });
   Some(bar)
}

fn card(slot: usize, held: &Held, left: Option<f32>) -> Option<RawDiv> {
   const EDGE: f32 = 0.45;

   let notice = &held.notice;
   let accent = argb_to_hsla(notice.accent.unwrap_or(BRAND));
   let [hue, saturation, lightness, _] = accent;
   let card = styled(gpui::v_stack(10.0)?, |style| {
      style.lengths(&style.at.padding, gpui_px(14.0));
      style.lengths(&style.at.border.corners, gpui_px(12.0));
      style.lengths(&style.at.border.widths, gpui_px(1.0));
      style.hsla(style.at.border.color, [hue, saturation, lightness, EDGE]);
      style.solid_background(background());
   });
   let mut card = holding(card, [header(&notice.source, held.id)?, words(notice)?]);
   if !notice.actions.is_empty() {
      card = gpui::push_div(card, buttons(slot, held.id, &notice.actions)?);
   }
   if let Some(left) = left {
      card = gpui::push_div(card, bar(left, accent)?);
   }
   Some(card)
}

fn more(waiting: usize) -> Option<RawDiv> {
   let label = text(&format!("+{waiting} more"), quiet(), 12.0, None)?;
   on_the_right(styled(label, |style| {
      let border = color_to_hsla(velacord_palette().border, None);
      let padding = style.at.padding;
      style.lengths(&[padding[TOP], padding[BOTTOM]], gpui_px(2.0));
      style.lengths(&[padding[RIGHT], padding[LEFT]], gpui_px(8.0));
      style.lengths(&style.at.border.corners, gpui_px(10.0));
      style.lengths(&style.at.border.widths, gpui_px(1.0));
      style.hsla(style.at.border.color, border);
      style.solid_background(background());
   }))
}

fn width(shown: &[Held]) -> f32 {
   const USUAL: f32 = 400.0;
   const FOR_MANY_BUTTONS: f32 = 460.0;

   if shown.iter().any(|held| held.notice.actions.len() > 2) {
      FOR_MANY_BUTTONS
   } else {
      USUAL
   }
}

pub unsafe fn build(window: *mut c_void, app: *mut c_void) -> Option<RawDiv> {
   const MARGIN: f32 = 16.0;

   let now = Instant::now();
   let mut board = locked(&BOARD);
   let waiting = board.waiting();
   let (shown, has_started) = board.show(now);
   drop(board);
   if has_started {
      STARTED.notify_one();
   }
   if shown.is_empty() {
      return None;
   }
   let mut stack = styled(gpui::v_stack(8.0)?, |style| {
      style.set(style.at.position, ABSOLUTE);
      style.length(style.at.inset[RIGHT], gpui_px(MARGIN));
      style.length(style.at.inset[BOTTOM], gpui_px(MARGIN));
      style.length(style.at.size[WIDE], gpui_px(width(&shown)));
   });
   modal::swallow_presses(&mut stack);
   if waiting > 0 {
      stack = gpui::push_div(stack, more(waiting)?);
   }
   let mut is_moving = false;
   for (slot, held) in shown.iter().enumerate() {
      let left = held.time_left(now);
      if let Some(card) = card(slot, held, left) {
         stack = gpui::push_div(stack, card);
         is_moving |= left.is_some_and(|left| left > 0.0);
      }
   }
   if is_moving {
      unsafe { modal::request_animation_frame(window, app) };
   }
   Some(stack)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_button_knows_its_notice() {
      for pressed in [(1, 0), (77, 2), (1 << 40, 255)] {
         let (id, action) = pressed;
         let pressed = Pressed { id, action };
         assert_eq!(Pressed::of(pressed.packed()), pressed);
      }
   }

   #[test]
   fn our_own_notices_carry_our_name() {
      assert_eq!(name_of("velacord"), "Velacord");
      assert_eq!(name_of("Velacord"), "Velacord");
      assert_eq!(name_of("message-logger"), display_name("message-logger"));
   }

   #[test]
   fn three_buttons_need_more_room() {
      let held = |actions| {
         Held {
            id:     1,
            notice: Notice {
               actions: (0..actions)
                  .map(|_| NoticeButton::new("Yes", true, || {}))
                  .collect(),
               ..Notice::plain("velacord", "title", None)
            }
            .into(),
            until:  None,
         }
      };
      assert_eq!(width(&[held(0), held(2)]), 400.0);
      assert_eq!(width(&[held(3), held(0)]), 460.0);
   }
}
