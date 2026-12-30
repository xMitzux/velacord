use std::mem::discriminant;

use super::icons::picture;
use crate::{
   PageCommand,
   wasm::bindings::velacord::api::view::{
      Front,
      Lettering,
      Part,
      Words,
   },
};

impl Part {
   pub(super) const fn control(&self) -> Option<PageCommand> {
      Some(match self {
         Self::Segments(_) => PageCommand::Segmented,
         Self::Radio(_) => PageCommand::Radio,
         Self::Checkbox(_) => PageCommand::Checkbox,
         Self::Slider(_) => PageCommand::Slider,
         Self::Progress(_) => PageCommand::Progress,
         Self::Badge(_) => PageCommand::Badge,
         Self::Card(_) => PageCommand::Card,
         Self::Stat(_) => PageCommand::Stat,
         Self::Split(_) => PageCommand::Split,
         Self::Item(_) => PageCommand::ListItem,
         Self::Row(_)
         | Self::Column(_)
         | Self::Scroll(_)
         | Self::Line
         | Self::Words(_)
         | Self::Picture(_)
         | Self::Icon(_)
         | Self::Button(_)
         | Self::Input(_)
         | Self::Toggle(_)
         | Self::Dropdown(_) => return None,
      })
   }

   pub(super) fn like(&self, other: &Self) -> bool {
      discriminant(self) == discriminant(other)
   }

   pub(super) const fn is_a_choice(&self) -> bool {
      matches!(self, Self::Dropdown(_) | Self::Segments(_) | Self::Radio(_))
   }

   pub(super) fn simpler(&self) -> Option<Self> {
      match self {
         Self::Radio(pick) => Some(Self::Segments(pick.clone())),
         Self::Badge(badge) => {
            Some(Self::Words(Words {
               text:      badge.text.clone(),
               color:     badge.color,
               lettering: Lettering::Label,
            }))
         },
         _ => None,
      }
   }

   pub(super) fn pictures(&self) -> Vec<&str> {
      match self {
         Self::Picture(shown) => vec![&shown.url],
         Self::Icon(icon) => picture(icon).into_iter().collect(),
         Self::Button(button) => button.icon.iter().filter_map(picture).collect(),
         Self::Item(item) => {
            let front = item.front.as_ref().and_then(|front| {
               match front {
                  Front::Dot(_) => None,
                  Front::Picture(url) => Some(url.as_str()),
                  Front::Icon((icon, _)) => picture(icon),
               }
            });
            let menu = item.menu.iter().filter_map(|row| row.icon.as_ref());
            front.into_iter().chain(menu.filter_map(picture)).collect()
         },
         _ => Vec::new(),
      }
   }

   pub(super) fn makes_sense(&self) -> bool {
      let Self::Slider(slider) = self else {
         return true;
      };
      let mut numbers = vec![slider.least, slider.most, slider.step, slider.at];
      numbers.extend(slider.notches.iter().map(|notch| notch.at));
      numbers.iter().all(|number| number.is_finite())
         && slider.least < slider.most
         && slider.step > 0.0
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::wasm::bindings::velacord::api::view::{
      Badge,
      Check,
      Notch,
      Pick,
      Slider,
   };

   #[test]
   fn a_slider_needs_real_numbers_in_order() {
      let slider = |least: f32, most: f32, step: f32, notch: f32| {
         let notches = vec![Notch {
            at:    notch,
            label: None,
         }];
         Part::Slider(Slider {
            at: 0.0,
            least,
            most,
            step,
            notches,
         })
         .makes_sense()
      };
      assert!(slider(0.0, 1.0, 0.1, 0.5));
      assert!(!slider(1.0, 1.0, 0.1, 0.5) && !slider(0.0, 1.0, 0.0, 0.5));
      assert!(!slider(0.0, f32::INFINITY, 0.1, 0.5) && !slider(0.0, 1.0, 0.1, f32::NAN));
   }

   #[test]
   fn what_discord_cannot_draw_has_a_simpler_form() {
      let radio = Part::Radio(Pick {
         chosen: Some("a".to_owned()),
         offers: Vec::new(),
      });
      assert!(
         matches!(radio.simpler(), Some(Part::Segments(pick)) if pick.chosen.as_deref() == Some("a"))
      );
      let badge = Part::Badge(Badge {
         text:  "New".to_owned(),
         color: Some(7),
      });
      assert!(matches!(
         badge.simpler(),
         Some(Part::Words(Words { text, color: Some(7), lettering: Lettering::Label })) if text == "New"
      ));
      assert!(Part::Line.simpler().is_none());
   }

   #[test]
   fn parts_are_alike_when_they_are_the_same_kind() {
      let check = |on| {
         Check {
            on,
            label: String::new(),
         }
      };
      assert!(Part::Toggle(check(true)).like(&Part::Toggle(check(false))));
      assert!(!Part::Toggle(check(true)).like(&Part::Checkbox(check(true))));
   }
}
