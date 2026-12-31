use std::sync::Mutex;

use super::{
   AUTO,
   CENTER_PACKED,
   invalidate,
   refilter,
   small_text,
};
use crate::{
   gpui::{
      self,
      BareBox,
      RawElement,
      gpui_px,
   },
   mana_theme::{
      color_as_hsla,
      velacord_palette,
   },
   presses::{
      self,
      Presses,
      WhenPressed,
   },
   shape::{
      BOTTOM,
      CENTERED_ITEMS,
      LEFT,
      POINTING_HAND,
      RIGHT,
      TALL,
      TOP,
      WIDE,
      holding,
      styled,
   },
   switches::locked,
};

pub const FONT: f32 = 11.0;

static BUTTONS: Mutex<Vec<Button>> = Mutex::new(Vec::new());
static PRESSES: Presses = Presses::new("velacord-server-list");

#[derive(Debug, PartialEq, Eq)]
pub struct Button {
   pub label: String,
   pub id:    u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
   Nothing,
   Words,
   Room,
}

struct Press;

impl WhenPressed for Press {
   fn press(held: u64) {
      PRESSES.send(held);
   }
}

pub fn set(button: Button) {
   let change = put(&mut locked(&BUTTONS), button);
   match change {
      Change::Nothing => {},
      Change::Words => invalidate(),
      Change::Room => refilter(),
   }
}

fn put(buttons: &mut Vec<Button>, new: Button) -> Change {
   let Some(known) = buttons.iter_mut().find(|button| button.id == new.id) else {
      buttons.push(new);
      return Change::Room;
   };
   if *known == new {
      return Change::Nothing;
   }
   let long = |button: &Button| button.label.chars().count();
   let change = if long(known) == long(&new) {
      Change::Words
   } else {
      Change::Room
   };
   *known = new;
   change
}

pub fn remove(ids: &[u64]) {
   let is_gone = locked(&BUTTONS)
      .extract_if(.., |button| ids.contains(&button.id))
      .count()
      > 0;
   if is_gone {
      refilter();
   }
}

fn drawn(draw: impl Fn(&Button) -> Option<BareBox>) -> Vec<BareBox> {
   locked(&BUTTONS).iter().filter_map(draw).collect()
}

pub fn put_below(home: *mut RawElement) {
   const GAP: f32 = 8.0;

   let buttons = drawn(pill);
   if buttons.is_empty() {
      return;
   }
   let Some(column) = gpui::pile_up(GAP) else {
      return;
   };
   let mut column = styled(column, |style| {
      style.length(style.at.padding[BOTTOM], gpui_px(GAP));
      style.set(style.at.flex.align, CENTERED_ITEMS);
   });
   if gpui::append_any(&mut column, unsafe { &mut *home }) {
      gpui::store_any(holding(column, buttons), home);
   }
}

pub fn buttons_by_home() -> Vec<BareBox> {
   const HEIGHT: f32 = 28.0;
   const INSIDE: f32 = 10.0;
   const OUTSIDE: f32 = 4.0;

   drawn(|button| {
      let beside = styled(pill(button)?, |style| {
         let (padding, margin) = (style.at.padding, style.at.margin);
         style.length(style.at.size[WIDE], AUTO);
         style.length(style.at.size[TALL], gpui_px(HEIGHT));
         style.lengths(&[padding[RIGHT], padding[LEFT]], gpui_px(INSIDE));
         style.lengths(&[margin[RIGHT], margin[LEFT]], gpui_px(OUTSIDE));
         style.float(style.at.flex.shrink, 0.0);
      });
      Some(beside)
   })
}

fn pill(button: &Button) -> Option<BareBox> {
   const WIDTH: f32 = 48.0;

   let palette = velacord_palette();
   let pill = styled(gpui::line_up(0.0, false)?, |style| {
      let padding = style.at.padding;
      style.lengths(&[padding[TOP], padding[BOTTOM]], gpui_px(4.0));
      style.length(style.at.size[WIDE], gpui_px(WIDTH));
      style.lengths(&style.at.border.corners, gpui_px(8.0));
      style.plain_ground(color_as_hsla(palette.raised_back));
      style.set(style.at.flex.align, CENTERED_ITEMS);
      style.set(style.at.flex.justify, CENTER_PACKED);
      style.set(style.at.cursor, POINTING_HAND);
   });
   #[cfg(all(windows, x86_desktop))]
   let pill = brighter_on_hover(pill, button.id);
   let label = small_text(&button.label, color_as_hsla(palette.quiet_text), FONT)?;
   let mut pill = gpui::append_box(pill, label);
   presses::listen::<Press>(&mut pill, button.id);
   Some(pill)
}

#[cfg(all(windows, x86_desktop))]
fn brighter_on_hover(mut pill: BareBox, id: u64) -> BareBox {
   const HOVERED: f32 = 0.1;

   let palette = velacord_palette();
   gpui::ground_on_hover(
      &mut pill,
      &format!("velacord-server-list-button-{id}"),
      color_as_hsla(palette.raised_back.mix(palette.text, HOVERED)),
   );
   pill
}

#[cfg(test)]
mod tests {
   use super::*;

   fn button(id: u64, label: &str) -> Button {
      Button {
         label: label.to_owned(),
         id,
      }
   }

   #[test]
   fn only_a_change_counts() {
      let mut buttons = Vec::new();
      assert_eq!(put(&mut buttons, button(1, "one")), Change::Room);
      assert_eq!(put(&mut buttons, button(2, "one")), Change::Room);
      assert_eq!(put(&mut buttons, button(1, "one")), Change::Nothing);
      assert_eq!(put(&mut buttons, button(1, "two")), Change::Words);
      assert_eq!(put(&mut buttons, button(1, "first")), Change::Room);
      assert_eq!(buttons, [button(1, "first"), button(2, "one")]);
   }
}
