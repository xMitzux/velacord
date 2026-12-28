use std::sync::Mutex;

use super::{
   AUTO,
   JUSTIFY_CENTER,
   refilter,
   small_text,
};
use crate::{
   gpui::{
      self,
      RawAnyElement,
      RawDiv,
      gpui_px,
   },
   mana_theme::{
      color_to_hsla,
      velacord_palette,
   },
   presses::{
      self,
      OnPress,
      Presses,
   },
   shape::{
      ALIGN_CENTER,
      BOTTOM,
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

struct Press;

impl OnPress for Press {
   fn press(held: u64) {
      PRESSES.send(held);
   }
}

pub fn set(button: Button) {
   if put(&mut locked(&BUTTONS), button) {
      refilter();
   }
}

fn put(buttons: &mut Vec<Button>, new: Button) -> bool {
   let known = buttons.iter_mut().find(|button| button.id == new.id);
   let is_new = known.as_deref() != Some(&new);
   match known {
      Some(known) => *known = new,
      None => buttons.push(new),
   }
   is_new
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

fn drawn(draw: impl Fn(&Button) -> Option<RawDiv>) -> Vec<RawDiv> {
   locked(&BUTTONS).iter().filter_map(draw).collect()
}

pub fn put_below(home: *mut RawAnyElement) {
   const GAP: f32 = 8.0;

   let buttons = drawn(pill);
   if buttons.is_empty() {
      return;
   }
   let Some(column) = gpui::v_stack(GAP) else {
      return;
   };
   let mut column = styled(column, |style| {
      style.length(style.at.padding[BOTTOM], gpui_px(GAP));
      style.set(style.at.flex.align, ALIGN_CENTER);
   });
   if gpui::push_any(&mut column, unsafe { &mut *home }) {
      gpui::write_any(holding(column, buttons), home);
   }
}

pub fn beside_home() -> Vec<RawDiv> {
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

fn pill(button: &Button) -> Option<RawDiv> {
   const WIDTH: f32 = 48.0;

   let palette = velacord_palette();
   let pill = styled(gpui::h_row(0.0, false)?, |style| {
      let padding = style.at.padding;
      style.lengths(&[padding[TOP], padding[BOTTOM]], gpui_px(4.0));
      style.length(style.at.size[WIDE], gpui_px(WIDTH));
      style.lengths(&style.at.border.corners, gpui_px(8.0));
      style.solid_background(color_to_hsla(palette.bg_surface, None));
      style.set(style.at.flex.align, ALIGN_CENTER);
      style.set(style.at.flex.justify, JUSTIFY_CENTER);
      style.set(style.at.cursor, POINTING_HAND);
   });
   #[cfg(all(windows, x86_desktop))]
   let pill = brighter_on_hover(pill, button.id);
   let label = small_text(&button.label, color_to_hsla(palette.text_muted, None), FONT)?;
   let mut pill = gpui::push_div(pill, label);
   presses::listen::<Press>(&mut pill, button.id);
   Some(pill)
}

#[cfg(all(windows, x86_desktop))]
fn brighter_on_hover(mut pill: RawDiv, id: u64) -> RawDiv {
   const HOVERED: f32 = 0.1;

   let palette = velacord_palette();
   gpui::hover_background(
      &mut pill,
      &format!("velacord-server-list-button-{id}"),
      color_to_hsla(palette.bg_surface.mix(palette.text, HOVERED), None),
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
      assert!(put(&mut buttons, button(1, "one")));
      assert!(put(&mut buttons, button(2, "one")));
      assert!(!put(&mut buttons, button(1, "one")));
      assert!(put(&mut buttons, button(1, "first")));
      assert_eq!(buttons, [button(1, "first"), button(2, "one")]);
   }
}
