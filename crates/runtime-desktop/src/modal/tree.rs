use std::{
   collections::BTreeSet,
   sync::{
      Arc,
      Mutex,
   },
};

use phoenix_runtime::{
   Align,
   EntryInSelect,
   IconChoice,
   KindOfPage,
   LookOfButton,
   MarkOnSlider,
   NodeOnPage,
   PageTouch,
   TextStyle,
};

use super::{
   actions::{
      Action,
      CHOSEN,
      CLICKED,
      TURNED,
      pressable,
   },
   body::Select,
   code::Code,
   fields::Shape,
   parts::{
      Canvas,
      NO_WRAP,
      SCROLL,
      black,
      full,
      mono,
      opaque,
      pixels,
      rounded_box,
      white,
   },
   redraw::force_redraw,
   spec::{
      OnEvent,
      OnText,
      OnTurn,
      WhenPressed,
   },
   typed_values::{
      self,
      FieldSpec,
      id_in_tree,
   },
   work::do_for_page,
};
use crate::{
   gpui::{
      BareBox,
      ButtonHeight,
      ButtonKind,
      FULL_WIDTH,
      can_dress_on_hover,
      chrome::{
         Hsla,
         faded,
      },
      gpui_px,
      ground_on_hover,
      hosted,
      intern_str,
      share_done,
      style::{
         CENTERED_ITEMS,
         END_PACKED,
         STARTING_ITEMS,
         STRETCHED_ITEMS,
         WRAP,
      },
      svg_as_any,
   },
   icons,
   switches::locked,
};

#[derive(Clone, Copy)]
struct Pressable {
   active:   bool,
   disabled: bool,
   style:    LookOfButton,
}

pub struct Tree<'a> {
   pub canvas:   &'a Canvas,
   pub on_event: &'a OnEvent,
   page:         u64,
}

const fn aligned(align: Align) -> u8 {
   match align {
      Align::Center => CENTERED_ITEMS,
      Align::End => END_PACKED,
      Align::Start => STARTING_ITEMS,
      Align::Stretch => STRETCHED_ITEMS,
   }
}

fn is_clock(text: &str) -> bool {
   let mut signs = text.bytes().enumerate();
   matches!(text.len(), 5 | 8)
      && signs.all(|(at, sign)| {
         match at % 3 {
            2 => sign == b':',
            _ => sign.is_ascii_digit(),
         }
      })
}

fn chosen_at(entries: &[EntryInSelect], chosen: Option<&str>) -> Option<usize> {
   let chosen = chosen?;
   entries.iter().position(|entry| entry.value == chosen)
}

fn names(entries: &[EntryInSelect]) -> Vec<&str> {
   entries.iter().map(|entry| entry.label.as_str()).collect()
}

impl<'a> Tree<'a> {
   pub const fn new(canvas: &'a Canvas, page: u64, on_event: &'a OnEvent) -> Self {
      Self {
         canvas,
         on_event,
         page,
      }
   }

   pub fn id(&self, node: &NodeOnPage) -> String {
      id_in_tree(self.page, node.key)
   }

   fn pressed(&self, node: &NodeOnPage) -> WhenPressed {
      let (on_event, key) = (Arc::clone(self.on_event), node.key);
      Arc::new(move || on_event(PageTouch::Pressed(key)))
   }

   fn turned(&self, node: &NodeOnPage) -> OnTurn {
      let (on_event, key) = (Arc::clone(self.on_event), node.key);
      Arc::new(move |on| on_event(PageTouch::Toggled(key, on)))
   }

   fn typed(&self, node: &NodeOnPage) -> OnText {
      let (on_event, key) = (Arc::clone(self.on_event), node.key);
      Arc::new(move |text| on_event(PageTouch::Typed(key, text)))
   }

   fn picked(&self, node: &NodeOnPage, entry: &EntryInSelect) -> WhenPressed {
      let (typed, value) = (self.typed(node), entry.value.clone());
      Arc::new(move || typed(value.clone()))
   }

   fn picks(&self, node: &NodeOnPage, entries: &[EntryInSelect]) -> u64 {
      let runs = entries.iter().map(|entry| self.picked(node, entry));
      Action::Choose(runs.collect()).keep()
   }

   fn all(&self, nodes: &[NodeOnPage]) -> impl Iterator<Item = BareBox> {
      nodes.iter().filter_map(|node| self.draw(node))
   }

   pub fn draw(&self, node: &NodeOnPage) -> Option<BareBox> {
      let Self { canvas, .. } = self;
      let ui = &canvas.ui;
      match &node.kind {
         KindOfPage::Column { align, gap } => {
            let first = node.children.first().map(|first| &first.kind);
            let is_figure = matches!(first, Some(KindOfPage::Image { .. }));
            let column = ui.stack(gap.px()).styled(|s| {
               s.set(s.at.flex.align, aligned(*align));
               if is_figure {
                  s.shrink(0.0);
               } else {
                  full(s);
               }
            });
            Some(column.with_all(self.all(&node.children)))
         },
         KindOfPage::Row { align, gap, wrap } => Some(self.row(node, *align, gap.px(), *wrap)),
         KindOfPage::Scroll {
            columns,
            max_height,
         } => Some(self.scroll(node, *columns, *max_height)),
         KindOfPage::Split { height, side } => Some(self.split(node, *side, *height)),
         KindOfPage::Card { accent, title } => {
            let color = accent.map(opaque);
            let title = title.as_deref().map(|title| self.card_title(title, color));
            let card = ui.stack(12.0).styled(|s| {
               full(s);
               s.pad(14.0);
               s.round(14.0);
               s.plain_ground(color.map_or(white(0.035), |color| faded(color, 0.09)));
            });
            let card = match title {
               Some(title) => card.with(title?),
               None => card,
            };
            Some(card.with_all(self.all(&node.children)))
         },
         KindOfPage::Divider => {
            Some(canvas.div().styled(|s| {
               s.size([FULL_WIDTH, gpui_px(1.0)]);
               s.plain_ground(faded(ui.colors.field, 1.0));
            }))
         },
         KindOfPage::Text { color, style, text } => {
            self.text(node, text, *style, color.map(opaque))
         },
         KindOfPage::Badge { color, text } => self.badge(text, *color),
         KindOfPage::Stat {
            accent,
            hint,
            label,
            value,
         } => self.stat(label, value, hint.as_deref(), accent.map(opaque)),
         KindOfPage::Progress { label, value } => {
            canvas.wide(hosted::progress(&self.id(node), *value, label)?)
         },
         KindOfPage::Icon(IconChoice::Url(address)) => canvas.image(address, [20; 2]),
         KindOfPage::Icon(icon @ (IconChoice::Svg(_) | IconChoice::Mana(_))) => {
            let icon = svg_as_any(icons::path(icon)?, gpui_px(20.0), ui.colors.muted)?;
            canvas.div().holding(icon)
         },
         KindOfPage::Image {
            width,
            height,
            url,
            pressable: is_pressable,
         } => {
            let mut image = canvas.image(url, [*width, *height])?;
            if *is_pressable {
               pressable(&mut image, self.pressed(node));
            }
            Some(image)
         },
         KindOfPage::Button { .. }
         | KindOfPage::Checkbox { .. }
         | KindOfPage::Toggle { .. }
         | KindOfPage::Input { .. }
         | KindOfPage::Slider { .. }
         | KindOfPage::Radio { .. }
         | KindOfPage::Segmented { .. }
         | KindOfPage::Select { .. }
         | KindOfPage::ListItem(_) => self.control(node),
      }
   }

   fn control(&self, node: &NodeOnPage) -> Option<BareBox> {
      let canvas = self.canvas;
      match &node.kind {
         KindOfPage::Button {
            icon,
            label,
            style,
            active,
            disabled,
         } => {
            let state = Pressable {
               active:   *active,
               disabled: *disabled,
               style:    *style,
            };
            let is_soft = matches!(
               style,
               LookOfButton::Ghost | LookOfButton::Icon | LookOfButton::Pill
            );
            let soft = (is_soft && can_dress_on_hover())
               .then(|| self.soft_button(node, label, icon.as_ref(), state));
            let button = || self.button(node, label, state);
            Some(soft.flatten().unwrap_or_else(button))
         },
         KindOfPage::Checkbox { checked, label } => {
            let number = Action::Turn(self.turned(node)).keep();
            let (id, table) = (self.id(node), &raw const TURNED);
            canvas.beside(hosted::checkbox(&id, label, *checked, table, number)?)
         },
         KindOfPage::Toggle { on, label } => {
            Some(canvas.switch(&self.id(node), label, None, *on, self.turned(node)))
         },
         KindOfPage::Input {
            placeholder,
            text,
            filled,
            multiline,
            ..
         } => {
            canvas.field(&FieldSpec {
               id:        &self.id(node),
               initial:   text,
               filled:    *filled,
               shape:     Shape {
                  multiline:   *multiline,
                  placeholder: intern_str(placeholder),
               },
               on_change: &self.typed(node),
            })
         },
         KindOfPage::Slider {
            value,
            min,
            max,
            step,
            marks,
         } => self.slider(node, [*min, *max, *step, *value], marks),
         KindOfPage::Radio { selected, entries } => {
            let chosen = chosen_at(entries, selected.as_deref());
            let key = self.page << 32 | u64::from(node.key);
            let (table, number) = (&raw const CHOSEN, self.picks(node, entries));
            let (group, names) = ("velacord-radio", names(entries));
            canvas.wide(hosted::radio(group, key, &names, chosen, table, number)?)
         },
         KindOfPage::Segmented { selected, entries } => {
            let chosen = chosen_at(entries, selected.as_deref());
            let (table, number) = (&raw const CHOSEN, self.picks(node, entries));
            let (id, names) = (self.id(node), names(entries));
            canvas.beside(hosted::segmented(&id, &names, chosen, table, number)?)
         },
         KindOfPage::Select { selected, entries } => {
            Some(self.select(node, entries, selected.as_deref()))
         },
         KindOfPage::ListItem(item) => self.list_item(node, item),
         _ => None,
      }
   }

   fn row(&self, node: &NodeOnPage, align: Align, gap: f32, wrap: bool) -> BareBox {
      let children = &node.children;
      let is_stat = |child: &NodeOnPage| matches!(child.kind, KindOfPage::Stat { .. });
      let row = self.canvas.ui.row(gap);
      if children.is_empty() || !children.iter().all(is_stat) {
         let row = row.styled(|s| {
            s.set(s.at.flex.align, aligned(align));
            s.set(s.at.flex.wrap, if wrap { WRAP } else { NO_WRAP });
         });
         return row.with_all(self.all(children));
      }
      let share = share_done(1.0 / pixels(u32::try_from(children.len()).unwrap_or(u32::MAX)));
      let row = row.styled(|s| {
         full(s);
         s.set(s.at.flex.align, STRETCHED_ITEMS);
         s.set(s.at.flex.wrap, NO_WRAP);
      });
      row.with_all(self.all(children).map(|tile| {
         tile.styled(|s| {
            s.wide(share);
            s.shrinks_to_nothing();
         })
      }))
   }

   fn scroll(&self, node: &NodeOnPage, columns: u8, max_height: Option<u32>) -> BareBox {
      let ui = &self.canvas.ui;
      let mut scroll = ui.stack(8.0).styled(full);
      if let Some(height) = max_height {
         let limited = scroll.styled(|s| {
            s.length(s.at.max_size[1], gpui_px(pixels(height)));
            s.set(s.at.overflow.y, SCROLL);
         });
         scroll = self.canvas.windows.identified(limited, &self.id(node));
      }
      if columns <= 1 {
         return scroll.with_all(self.all(&node.children));
      }
      let rows = node.children.chunks(columns.into());
      scroll.with_all(rows.map(|row| ui.row(8.0).with_all(self.all(row))))
   }

   fn split(&self, node: &NodeOnPage, side: u32, height: Option<u32>) -> BareBox {
      let canvas = self.canvas;
      let row = canvas.ui.row(14.0).styled(|s| {
         full(s);
         s.set(s.at.flex.align, STRETCHED_ITEMS);
         if let Some(height) = height {
            s.length(s.at.size[1], gpui_px(pixels(height)));
         }
      });
      let border = || {
         canvas.div().styled(|s| {
            s.wide(gpui_px(1.0));
            s.shrink(0.0);
            s.plain_ground(faded(canvas.ui.colors.line, 0.5));
         })
      };
      let children = node.children.iter().enumerate();
      children.fold(row, |row, (at, child)| {
         let Some(part) = self.draw(child) else {
            return row;
         };
         if at == 0 {
            return row.with(part.styled(|s| {
               s.wide(gpui_px(pixels(side)));
               s.shrink(0.0);
            }));
         }
         row.with(border()).with(part.styled(|s| {
            full(s);
            s.shrinks_to_nothing();
         }))
      })
   }

   fn card_title(&self, title: &str, accent: Option<Hsla>) -> Option<BareBox> {
      let canvas = self.canvas;
      let dot = accent.map(|color| canvas.div().styled(|s| rounded_box(s, 8.0, 3.0, color)));
      let title = canvas.heavy(title, canvas.ui.colors.text, 14.0, 650.0)?;
      Some(canvas.ui.row(8.0).with_all(dot).with(title))
   }

   fn stat(
      &self,
      label: &str,
      value: &str,
      hint: Option<&str>,
      accent: Option<Hsla>,
   ) -> Option<BareBox> {
      let canvas = self.canvas;
      let colors = &canvas.ui.colors;
      let tile = canvas.ui.stack(3.0).styled(|s| {
         s.length(s.at.min_size[0], gpui_px(120.0));
         s.inset_both(14.0, 12.0);
         s.round(10.0);
         s.plain_ground(black(0.22));
      });
      let label = canvas.heavy(&label.to_uppercase(), colors.muted, 10.5, 700.0)?;
      let value = canvas.heavy(value, accent.unwrap_or(colors.text), 22.0, 750.0)?;
      let hint = hint.and_then(|hint| canvas.quiet(hint, 12.0));
      Some(tile.with(label).with(value).with_all(hint))
   }

   fn badge(&self, text: &str, color: Option<u32>) -> Option<BareBox> {
      let canvas = self.canvas;
      if !can_dress_on_hover() {
         let color = color.map(|rgb| rgb << 8 | 0xFF);
         return canvas.beside(hosted::badge(text, color)?);
      }
      let color = color.map_or(canvas.ui.colors.muted, opaque);
      let pill = canvas.ui.row(0.0).styled(|s| {
         s.shrink(0.0);
         s.inset_both(6.0, 1.0);
         s.round(4.0);
         s.plain_ground(faded(color, 0.16));
      });
      Some(pill.with(canvas.heavy(&text.to_uppercase(), color, 10.0, 700.0)?))
   }

   fn text(
      &self,
      node: &NodeOnPage,
      text: &str,
      style: TextStyle,
      color: Option<Hsla>,
   ) -> Option<BareBox> {
      let canvas = self.canvas;
      let quiet = color.or(Some(canvas.ui.colors.muted));
      let (size, color) = match style {
         TextStyle::Body => (13.5, color),
         TextStyle::Muted => (13.5, quiet),
         TextStyle::Label => (12.0, quiet),
         TextStyle::Heading => (17.0, color),
         TextStyle::Code { highlight } => {
            let around = canvas.ui.stack(0.0).styled(full);
            let code = Code {
               id: &self.id(node),
               text,
               monospace: true,
               highlight,
            };
            return Some(canvas.code(around, &code, self.page, node.key.into()));
         },
      };
      text.lines().try_fold(canvas.ui.stack(2.0), |block, line| {
         let drawn = canvas.words(line, color, size)?;
         let drawn = if is_clock(line) {
            drawn.styled(mono)
         } else {
            drawn
         };
         Some(block.with(drawn))
      })
   }

   fn slider(&self, node: &NodeOnPage, set: [f32; 4], marks: &[MarkOnSlider]) -> Option<BareBox> {
      const ROOM_FOR_THE_BUBBLE: f32 = 6.0;
      let id = self.id(node);
      let (entity, dragged) = unsafe { typed_values::slider(self.canvas.app, &id, set) }?;
      if let Some(value) = dragged {
         let typed = self.typed(node);
         do_for_page(move || typed(value.to_string()));
      }
      let marks: Vec<(f32, Option<&str>)> = marks
         .iter()
         .map(|mark| (mark.value, mark.label.as_deref()))
         .collect();
      let has_names = marks.iter().any(|(_, name)| name.is_some());
      let slider = unsafe { hosted::slider(&id, (&raw const entity).cast(), &marks) }?;
      let around = self.canvas.wide(slider)?;
      if has_names {
         return Some(around);
      }
      Some(around.styled(|s| s.length(s.at.padding[0], gpui_px(ROOM_FOR_THE_BUBBLE))))
   }

   fn select(&self, node: &NodeOnPage, entries: &[EntryInSelect], chosen: Option<&str>) -> BareBox {
      static OPEN: Mutex<BTreeSet<(u64, u32)>> = Mutex::new(BTreeSet::new());
      let place = (self.page, node.key);
      let turn = move |open: bool| {
         let mut menus = locked(&OPEN);
         if open {
            menus.insert(place);
         } else {
            menus.remove(&place);
         }
         drop(menus);
         force_redraw();
      };
      let is_open = locked(&OPEN).contains(&place);
      let toggle: WhenPressed = Arc::new(move || turn(!is_open));
      let chosen = chosen_at(entries, chosen);
      let options: Vec<(String, bool, WhenPressed)> = entries
         .iter()
         .enumerate()
         .map(|(at, entry)| {
            let picked = self.picked(node, entry);
            let run = move || {
               turn(false);
               picked();
            };
            (
               entry.label.clone(),
               chosen == Some(at),
               Arc::new(run) as WhenPressed,
            )
         })
         .collect();
      let block = self.canvas.ui.stack(0.0).styled(full);
      self.canvas.select(block, &Select {
         id:      &self.id(node),
         shown:   chosen.map_or("", |at| &entries[at].label),
         open:    is_open,
         checks:  false,
         toggle:  &toggle,
         options: &options,
      })
   }

   fn button(
      &self,
      node: &NodeOnPage,
      label: &str,
      Pressable {
         active,
         disabled,
         style,
      }: Pressable,
   ) -> BareBox {
      let canvas = self.canvas;
      let variant = match style {
         LookOfButton::Danger => ButtonKind::Critical,
         LookOfButton::Primary => ButtonKind::Primary,
         _ if active => ButtonKind::Primary,
         _ => ButtonKind::Secondary,
      };
      let run: WhenPressed = if disabled {
         Arc::new(|| {})
      } else {
         self.pressed(node)
      };
      let called_on_click = canvas.handler(&CLICKED, Action::Press(run));
      let (id, look) = (self.id(node), (variant, ButtonHeight::Small));
      canvas
         .div()
         .with_button(canvas.ui.kit.button(&id, label, look, called_on_click))
   }

   fn soft_button(
      &self,
      node: &NodeOnPage,
      label: &str,
      icon: Option<&IconChoice>,
      Pressable {
         active,
         disabled,
         style,
      }: Pressable,
   ) -> Option<BareBox> {
      const GREY: Hsla = [0.0, 0.0, 0.6, 0.45];
      let canvas = self.canvas;
      let colors = &canvas.ui.colors;
      let color = match (disabled, active) {
         (true, _) => GREY,
         (false, true) => colors.text,
         (false, false) => colors.muted,
      };
      let is_pill = style == LookOfButton::Pill;
      let fill = match (active, is_pill) {
         (true, true) => Some(faded(colors.accent, 0.28)),
         (true, false) => Some(faded(colors.accent, 0.22)),
         (false, true) => Some(white(0.06)),
         (false, false) => None,
      };
      let icon = icon.and_then(icons::path);
      let is_icon_alone = style == LookOfButton::Icon && icon.is_some();
      let icon = icon.and_then(|path| svg_as_any(path, gpui_px(16.0), color));
      let words = if is_icon_alone {
         None
      } else {
         Some(canvas.heavy(label, color, 13.0, 550.0)?)
      };
      let cell = canvas.ui.row(6.0).styled(|s| {
         s.shrink(0.0);
         if is_icon_alone {
            s.pad(6.0);
         } else {
            s.inset_both(10.0, 4.0);
         }
         s.round(if is_pill { 999.0 } else { 8.0 });
         if let Some(fill) = fill {
            s.plain_ground(fill);
         }
      });
      let cell = match icon {
         Some(icon) => cell.holding(icon)?,
         None => cell,
      };
      let mut cell = cell.with_all(words);
      if disabled {
         return Some(cell);
      }
      ground_on_hover(&mut cell, &self.id(node), white(0.09));
      pressable(&mut cell, self.pressed(node)).then_some(cell)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_clock_is_pairs_of_digits_with_colons() {
      for (text, expected) in [
         ("09:07", true),
         ("23:59:59", true),
         ("9:07", false),
         ("09.07", false),
         ("0a:07", false),
         ("09:07:5", false),
         ("09:07:05:01", false),
         ("::::::::", false),
         ("", false),
      ] {
         assert_eq!(is_clock(text), expected, "{text}");
      }
   }

   #[test]
   fn the_chosen_entry_is_found_by_its_value() {
      let entry = |label: &str, value: &str| {
         EntryInSelect {
            label: label.to_owned(),
            value: value.to_owned(),
         }
      };
      let entries = [entry("One", "1"), entry("Two", "2")];
      assert_eq!(chosen_at(&entries, Some("2")), Some(1));
      assert_eq!(chosen_at(&entries, Some("Two")), None);
      assert_eq!(chosen_at(&entries, None), None);
      assert_eq!(names(&entries), ["One", "Two"]);
   }
}
