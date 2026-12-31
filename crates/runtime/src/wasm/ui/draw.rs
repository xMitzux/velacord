use super::tree::{
   Data,
   Keys,
   Tree,
};
use crate::{
   Align,
   DialogSize,
   EntryInSelect,
   KindOfPage,
   Lead,
   ListItem,
   LookOfButton,
   LookOfRow,
   MarkOnSlider,
   NodeOnPage,
   Space,
   TextStyle,
   wasm::bindings::velacord::api::{
      screen::DialogSize as Size,
      view::{
         self,
         Align as Lean,
         ButtonLook,
         Front,
         Gap,
         Lettering,
         Part,
         Pick,
      },
   },
};

impl From<Gap> for Space {
   fn from(gap: Gap) -> Self {
      match gap {
         Gap::None => Self::None,
         Gap::Tiny => Self::Xs,
         Gap::Small => Self::Sm,
         Gap::Medium => Self::Md,
         Gap::Large => Self::Lg,
         Gap::Huge => Self::Xl,
      }
   }
}

impl From<Lean> for Align {
   fn from(align: Lean) -> Self {
      match align {
         Lean::Start => Self::Start,
         Lean::Middle => Self::Center,
         Lean::End => Self::End,
         Lean::Stretch => Self::Stretch,
      }
   }
}

impl From<ButtonLook> for LookOfButton {
   fn from(look: ButtonLook) -> Self {
      match look {
         ButtonLook::Main => Self::Primary,
         ButtonLook::Second => Self::Secondary,
         ButtonLook::Bare => Self::Ghost,
         ButtonLook::Pill => Self::Pill,
         ButtonLook::Symbol => Self::Icon,
         ButtonLook::Danger => Self::Danger,
      }
   }
}

impl From<Size> for DialogSize {
   fn from(size: Size) -> Self {
      match size {
         Size::Small => Self::Small,
         Size::Medium => Self::Medium,
         Size::Large => Self::Large,
         Size::Side => Self::Side,
      }
   }
}

impl From<Front> for Lead {
   fn from(front: Front) -> Self {
      match front {
         Front::Dot(color) => Self::Dot(color),
         Front::Picture(url) => Self::Picture(url),
         Front::Icon((icon, color)) => Self::Glyph(icon.into(), color),
      }
   }
}

impl Tree {
   pub(super) fn draw(&self, keys: &mut Keys) -> NodeOnPage {
      let (key, kind) = {
         let data = self.data();
         (data.key, data.kind())
      };
      keys.insert(key, self.weak());
      NodeOnPage {
         key,
         kind,
         children: self
            .children()
            .iter()
            .map(|child| child.draw(keys))
            .collect(),
      }
   }
}

impl Data {
   fn options(&self, pick: &Pick) -> (Vec<EntryInSelect>, Option<String>) {
      let entries = pick.offers.iter().map(|offer| {
         EntryInSelect {
            value: offer.value.clone(),
            label: offer.label.clone(),
         }
      });
      let chosen = self.typed.as_ref().or(pick.chosen.as_ref());
      (entries.collect(), chosen.cloned())
   }

   const fn style(&self, lettering: Lettering) -> TextStyle {
      match lettering {
         Lettering::Normal => TextStyle::Body,
         Lettering::Quiet => TextStyle::Muted,
         Lettering::Title => TextStyle::Heading,
         Lettering::Label => TextStyle::Label,
         Lettering::Code => {
            TextStyle::Code {
               highlight: self.highlight,
            }
         },
      }
   }

   fn kind(&self) -> KindOfPage {
      match &self.part {
         Part::Row(row) => {
            KindOfPage::Row {
               gap:   row.gap.into(),
               align: row.align.into(),
               wrap:  row.wraps,
            }
         },
         Part::Column(column) => {
            KindOfPage::Column {
               gap:   column.gap.into(),
               align: column.align.into(),
            }
         },
         Part::Split(split) => {
            KindOfPage::Split {
               side:   split.side_width,
               height: split.height,
            }
         },
         Part::Scroll(scroll) => {
            KindOfPage::Scroll {
               max_height: scroll.tallest,
               columns:    scroll.columns,
            }
         },
         Part::Card(card) => {
            KindOfPage::Card {
               title:  card.title.clone(),
               accent: card.edge,
            }
         },
         Part::Line => KindOfPage::Divider,
         Part::Words(words) => {
            KindOfPage::Text {
               text:  words.text.clone(),
               color: words.color,
               style: self.style(words.lettering),
            }
         },
         Part::Badge(badge) => {
            KindOfPage::Badge {
               text:  badge.text.clone(),
               color: badge.color,
            }
         },
         Part::Stat(stat) => {
            KindOfPage::Stat {
               label:  stat.label.clone(),
               value:  stat.value.clone(),
               hint:   stat.hint.clone(),
               accent: stat.color,
            }
         },
         Part::Picture(picture) => {
            KindOfPage::Image {
               url:       picture.url.clone(),
               width:     picture.width,
               height:    picture.height,
               pressable: self.tag != 0,
            }
         },
         Part::Icon(icon) => KindOfPage::Icon(icon.clone().into()),
         Part::Item(item) => {
            KindOfPage::ListItem(ListItem {
               label:     item.label.clone(),
               color:     item.color,
               lead:      item.front.clone().map(Lead::from),
               active:    item.active,
               pressable: item.pressable,
               menu:      item.menu.iter().cloned().map(LookOfRow::from).collect(),
               profile:   self.profile,
            })
         },
         Part::Button(button) => {
            KindOfPage::Button {
               label:    button.label.clone(),
               icon:     button.icon.clone().map(Into::into),
               style:    button.look.into(),
               active:   button.active,
               disabled: button.disabled,
            }
         },
         Part::Input(input) => {
            KindOfPage::Input {
               text:        self.typed.as_ref().unwrap_or(&input.text).clone(),
               filled:      self.filled,
               placeholder: input.hint.clone(),
               multiline:   input.many_lines,
               search:      matches!(input.look, view::InputLook::Search),
            }
         },
         Part::Toggle(check) => {
            KindOfPage::Toggle {
               label: check.label.clone(),
               on:    check.on,
            }
         },
         Part::Checkbox(check) => {
            KindOfPage::Checkbox {
               label:   check.label.clone(),
               checked: check.on,
            }
         },
         Part::Dropdown(pick) => {
            let (entries, selected) = self.options(pick);
            KindOfPage::Select { entries, selected }
         },
         Part::Segments(pick) => {
            let (entries, selected) = self.options(pick);
            KindOfPage::Segmented { entries, selected }
         },
         Part::Radio(pick) => {
            let (entries, selected) = self.options(pick);
            KindOfPage::Radio { entries, selected }
         },
         Part::Slider(slider) => {
            let marks = slider.notches.iter().map(|notch| {
               MarkOnSlider {
                  value: notch.at,
                  label: notch.label.clone(),
               }
            });
            KindOfPage::Slider {
               min:   slider.least,
               max:   slider.most,
               step:  slider.step,
               value: slider.at.clamp(slider.least, slider.most),
               marks: marks.collect(),
            }
         },
         Part::Progress(progress) => {
            KindOfPage::Progress {
               value: progress.done.max(0.0).min(1.0),
               label: progress.label.clone(),
            }
         },
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn drawn(part: Part, typed: Option<&str>) -> KindOfPage {
      let tree = Tree::new(0, part);
      tree.data().typed = typed.map(str::to_owned);
      tree.draw(&mut Keys::new()).kind
   }

   #[test]
   fn what_was_typed_wins_over_what_was_there() {
      let input = || {
         Part::Input(view::Input {
            look:       view::InputLook::Search,
            hint:       String::new(),
            text:       "first".to_owned(),
            many_lines: false,
         })
      };
      assert!(
         matches!(drawn(input(), None), KindOfPage::Input { text, search: true, .. } if text == "first")
      );
      assert!(
         matches!(drawn(input(), Some("")), KindOfPage::Input { text, .. } if text.is_empty())
      );
      let select = || {
         Part::Radio(Pick {
            chosen: Some("a".to_owned()),
            offers: Vec::new(),
         })
      };
      assert!(
         matches!(drawn(select(), Some("b")), KindOfPage::Radio { selected: Some(chosen), .. } if chosen == "b")
      );
      assert!(
         matches!(drawn(select(), None), KindOfPage::Radio { selected: Some(chosen), .. } if chosen == "a")
      );
   }

   #[test]
   fn a_bar_stays_between_empty_and_full() {
      let bar = |done: f32| {
         match drawn(
            Part::Progress(view::Progress {
               done,
               label: String::new(),
            }),
            None,
         ) {
            KindOfPage::Progress { value, .. } => value,
            _ => f32::NAN,
         }
      };
      let shown = [f32::NAN, -3.0, 0.25, 9.0].map(bar);
      assert_eq!(
         shown.map(f32::to_bits),
         [0.0_f32, 0.0, 0.25, 1.0].map(f32::to_bits)
      );
   }

   #[test]
   fn every_part_can_be_found_by_its_key() {
      let line = || Tree::new(0, Part::Line);
      let (root, child) = (line(), line());
      root.put_in(&child, None).unwrap();
      let mut keys = Keys::new();
      let drawn = root.draw(&mut keys);
      assert_eq!(keys.len(), 2);
      let found = keys[&drawn.children[0].key].reach().unwrap();
      assert!(found.is(&child));
   }
}
