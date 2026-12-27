use super::{
   tree::{
      Data,
      Keys,
      Made,
      Tree,
   },
   ui,
};
use crate::{
   Align,
   ButtonStyle,
   ChoiceSpec,
   DialogSize,
   Lead,
   ListItem,
   PageKind,
   PageNode,
   SelectEntry,
   SliderMark,
   Space,
   TextStyle,
};

macro_rules! same_names {
   ($($from:ident: $($name:ident)*;)*) => {
      $(impl From<ui::$from> for $from {
         fn from(from: ui::$from) -> Self {
            match from {
               $(ui::$from::$name => Self::$name,)*
            }
         }
      })*
   };
}

same_names! {
   Space: None Xs Sm Md Lg Xl;
   Align: Start Center End Stretch;
   ButtonStyle: Primary Secondary Ghost Pill Icon Danger;
   DialogSize: Small Medium Large Side;
}

impl From<ui::Lead> for Lead {
   fn from(lead: ui::Lead) -> Self {
      match lead {
         ui::Lead::Dot(color) => Self::Dot(color),
         ui::Lead::Picture(url) => Self::Picture(url),
         ui::Lead::Glyph(glyph) => Self::Glyph(glyph.icon.into(), glyph.color),
      }
   }
}

impl Tree {
   pub(super) fn draw(&self, keys: &mut Keys) -> PageNode {
      let (key, kind) = {
         let data = self.data();
         (data.key, data.kind())
      };
      keys.insert(key, self.weak());
      PageNode {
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
   fn options(&self, select: &ui::Select) -> (Vec<SelectEntry>, Option<String>) {
      let entries = select.entries.iter().map(|entry| {
         SelectEntry {
            value: entry.value.clone(),
            label: entry.label.clone(),
         }
      });
      (
         entries.collect(),
         self.typed.clone().or_else(|| select.selected.clone()),
      )
   }

   fn kind(&self) -> PageKind {
      match &self.made {
         Made::Component(component) => self.component(component),
         Made::Select(select) => {
            let (entries, selected) = self.options(select);
            PageKind::Select { entries, selected }
         },
         Made::Segmented(select) => {
            let (entries, selected) = self.options(select);
            PageKind::Segmented { entries, selected }
         },
         Made::Radio(select) => {
            let (entries, selected) = self.options(select);
            PageKind::Radio { entries, selected }
         },
         Made::Checkbox(ui::Checkbox { label, checked }) => {
            PageKind::Checkbox {
               label:   label.clone(),
               checked: *checked,
            }
         },
         Made::Slider(slider) => {
            let marks = slider.marks.iter().map(|mark| {
               SliderMark {
                  value: mark.value,
                  label: mark.label.clone(),
               }
            });
            PageKind::Slider {
               min:   slider.min,
               max:   slider.max,
               step:  slider.step,
               value: slider.value.clamp(slider.min, slider.max),
               marks: marks.collect(),
            }
         },
         Made::Progress(progress) => {
            PageKind::Progress {
               value: progress.value.max(0.0).min(1.0),
               label: progress.label.clone(),
            }
         },
         Made::Badge(ui::Badge { text, color }) => {
            PageKind::Badge {
               text:  text.clone(),
               color: *color,
            }
         },
         Made::Card(ui::Card { title, accent }) => {
            PageKind::Card {
               title:  title.clone(),
               accent: *accent,
            }
         },
         Made::Stat(stat) => {
            PageKind::Stat {
               label:  stat.label.clone(),
               value:  stat.value.clone(),
               hint:   stat.hint.clone(),
               accent: stat.accent,
            }
         },
         Made::Split(ui::Split { side, height }) => {
            PageKind::Split {
               side:   *side,
               height: *height,
            }
         },
         Made::ListItem(item) => {
            PageKind::ListItem(ListItem {
               label:     item.label.clone(),
               color:     item.color,
               lead:      item.lead.clone().map(Lead::from),
               active:    item.active,
               pressable: item.pressable,
               menu:      item.menu.iter().cloned().map(ChoiceSpec::from).collect(),
               profile:   self.profile,
            })
         },
      }
   }

   fn component(&self, component: &ui::Component) -> PageKind {
      match component {
         ui::Component::Row(row) => {
            PageKind::Row {
               gap:   row.gap.into(),
               align: row.align.into(),
               wrap:  row.wrap,
            }
         },
         ui::Component::Column(column) => {
            PageKind::Column {
               gap:   column.gap.into(),
               align: column.align.into(),
            }
         },
         ui::Component::Scroll(ui::Scroll {
            max_height,
            columns,
         }) => {
            PageKind::Scroll {
               max_height: *max_height,
               columns:    *columns,
            }
         },
         ui::Component::Text(text) => {
            PageKind::Text {
               text:  text.value.clone(),
               color: text.color,
               style: match text.style {
                  ui::TextStyle::Heading => TextStyle::Heading,
                  ui::TextStyle::Label => TextStyle::Label,
                  ui::TextStyle::Body => TextStyle::Body,
                  ui::TextStyle::Muted => TextStyle::Muted,
                  ui::TextStyle::Code => {
                     TextStyle::Code {
                        highlight: self.highlight,
                     }
                  },
               },
            }
         },
         ui::Component::Input(input) => {
            PageKind::Input {
               text:        self.typed.as_ref().unwrap_or(&input.initial).clone(),
               placeholder: input.placeholder.clone(),
               multiline:   input.multiline,
               search:      matches!(input.style, ui::InputStyle::Search),
            }
         },
         ui::Component::Button(button) => {
            PageKind::Button {
               label:    button.label.clone(),
               icon:     button.icon.clone().map(Into::into),
               style:    button.style.into(),
               active:   button.active,
               disabled: button.disabled,
            }
         },
         ui::Component::Toggle(ui::Toggle { label, on }) => {
            PageKind::Toggle {
               label: label.clone(),
               on:    *on,
            }
         },
         ui::Component::Image(image) => {
            PageKind::Image {
               url:       image.url.clone(),
               width:     image.width,
               height:    image.height,
               pressable: self.tag != 0,
            }
         },
         ui::Component::Icon(icon) => PageKind::Icon(icon.clone().into()),
         ui::Component::Divider => PageKind::Divider,
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn drawn(made: Made, typed: Option<&str>) -> PageKind {
      let tree = Tree::new(0, made);
      tree.data().typed = typed.map(str::to_owned);
      tree.draw(&mut Keys::new()).kind
   }

   #[test]
   fn what_was_typed_wins_over_what_was_there() {
      let input = || {
         Made::Component(ui::Component::Input(ui::Input {
            initial:     "first".to_owned(),
            placeholder: String::new(),
            style:       ui::InputStyle::Search,
            multiline:   false,
         }))
      };
      assert!(
         matches!(drawn(input(), None), PageKind::Input { text, search: true, .. } if text == "first")
      );
      assert!(matches!(drawn(input(), Some("")), PageKind::Input { text, .. } if text.is_empty()));
      let select = || {
         Made::Radio(ui::Select {
            entries:  Vec::new(),
            selected: Some("a".to_owned()),
         })
      };
      assert!(
         matches!(drawn(select(), Some("b")), PageKind::Radio { selected: Some(chosen), .. } if chosen == "b")
      );
      assert!(
         matches!(drawn(select(), None), PageKind::Radio { selected: Some(chosen), .. } if chosen == "a")
      );
   }

   #[test]
   fn a_bar_stays_between_empty_and_full() {
      let bar = |value: f32| {
         match drawn(
            Made::Progress(ui::Progress {
               value,
               label: String::new(),
            }),
            None,
         ) {
            PageKind::Progress { value, .. } => value,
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
      let line = || Tree::new(0, Made::Component(ui::Component::Divider));
      let (root, child) = (line(), line());
      root.put_in(&child, None).unwrap();
      let mut keys = Keys::new();
      let drawn = root.draw(&mut keys);
      assert_eq!(keys.len(), 2);
      let found = keys[&drawn.children[0].key].reach().unwrap();
      assert!(found.is(&child));
   }
}
