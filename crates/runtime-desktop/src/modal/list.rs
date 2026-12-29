use std::{
   array,
   sync::{
      Arc,
      Mutex,
   },
};

use phoenix_runtime::{
   IconChoice,
   Lead,
   ListItem,
   PageNode,
   PageTouch,
   Person,
   RowLook,
};

use super::{
   actions::{
      self,
      Action,
      pressable,
   },
   parts::{
      Canvas,
      covering,
      full,
      opaque,
      rounded_box,
      white,
   },
   press::{
      Hears,
      Press,
      block_mouse,
      listen,
      listener,
      swallow_presses,
   },
   redraw::refresh_overlays,
   spec::{
      OnEvent,
      OnPress,
   },
   stage,
   tree::Tree,
   work::page_work,
};
use crate::{
   gpui::{
      self,
      ClosureTable,
      RawDiv,
      chrome::{
         Hsla,
         faded,
      },
      gpui_px,
      hover_background,
      push_any,
   },
   icons,
   mana_theme::{
      color_to_hsla,
      velacord_palette,
   },
   switches::locked,
};

#[derive(Clone)]
pub struct ListRow {
   key:        u32,
   on_event:   OnEvent,
   is_pressed: bool,
   menu:       Vec<RowLook>,
   profile:    Option<Person>,
}

#[derive(Clone)]
struct Menu {
   row:    ListRow,
   at:     [f32; 2],
   window: u64,
}

static MENU: Mutex<Option<Menu>> = Mutex::new(None);
static ROOM: Mutex<[f32; 4]> = Mutex::new([0.0; 4]);

const MENU_WIDE: f32 = 208.0;
const MENU_ROW: f32 = 34.0;
const MENU_PAD: f32 = 6.0;
const MENU_EDGE: f32 = 8.0;

pub fn room_is(bounds: [f32; 4]) {
   *locked(&ROOM) = bounds;
}

pub fn close_menu() -> bool {
   let was_open = locked(&MENU).take().is_some();
   if was_open {
      refresh_overlays();
   }
   was_open
}

fn menu_place(at: [f32; 2], rows: usize, room: [f32; 2]) -> [f32; 2] {
   let rows = f32::from(u16::try_from(rows).unwrap_or(u16::MAX));
   let size = [MENU_WIDE, rows.mul_add(MENU_ROW, MENU_PAD * 2.0)];
   array::from_fn(|axis| {
      let last = room[axis] - size[axis] - MENU_EDGE;
      at[axis].min(last).max(MENU_EDGE)
   })
}

impl Menu {
   fn over(menu: &mut Option<Self>, window: u64) -> Option<Self> {
      *menu = menu.take().filter(|menu| menu.window == window);
      menu.clone()
   }
}

struct Row;
struct Away;

impl Hears for Row {
   fn hear(press: &Press) {
      if !press.is_hit() {
         return;
      }
      let (Some(window), Some(Action::Row(row))) = (stage::open_number(), actions::numbered(press))
      else {
         return;
      };
      if let Some([x, y]) = press.right_at() {
         if !row.menu.is_empty() {
            let [left, top, ..] = *locked(&ROOM);
            let at = [x - left, y - top];
            *locked(&MENU) = Some(Menu { row, at, window });
            refresh_overlays();
         }
      } else if press.is_left() {
         row.press(press);
      }
   }
}

impl Hears for Away {
   fn hear(press: &Press) {
      if press.is_hit() {
         close_menu();
         press.stop();
      }
   }
}

impl ListRow {
   fn press(self, press: &Press) {
      if let Some((person, bounds)) = self.profile.zip(press.bounds()) {
         let (window, app) = (press.window.cast_mut(), press.app.cast());
         unsafe { crate::profile_card::open(person, bounds, window, app) };
      }
      if self.is_pressed {
         page_work(move || (self.on_event)(PageTouch::Pressed(self.key)));
      }
   }

   fn picks(&self, at: usize) -> OnPress {
      let (on_event, key) = (Arc::clone(&self.on_event), self.key);
      Arc::new(move || {
         close_menu();
         on_event(PageTouch::Typed(key, at.to_string()));
      })
   }
}

impl Tree<'_> {
   pub fn list_item(&self, node: &PageNode, item: &ListItem) -> Option<RawDiv> {
      static ROW: ClosureTable = listener::<Row>();
      let canvas = self.canvas;
      let colors = &canvas.ui.colors;
      let has_picture = matches!(item.lead, Some(Lead::Picture(_)));
      let reacts = item.pressable || item.profile.is_some() || !item.menu.is_empty();
      let color = match item.color {
         Some(rgb) => opaque(rgb),
         None if item.active || !item.pressable => colors.text,
         None => colors.muted,
      };
      let [gap, down] = if has_picture { [10.0, 4.0] } else { [9.0, 5.0] };
      let row = canvas.ui.row(gap).styled(|s| {
         full(s);
         s.shrink(0.0);
         s.pad_xy(if reacts { 8.0 } else { 4.0 }, down);
         s.round(6.0);
         if item.active {
            s.solid_background(faded(colors.text, 0.1));
         }
      });
      let lead = item.lead.as_ref().and_then(|lead| canvas.lead(lead));
      let mut row = row
         .with_all(lead)
         .with(canvas.one_line(&item.label, color)?);
      if !reacts {
         return Some(row);
      }
      if !item.active {
         hover_background(&mut row, &self.id(node), faded(colors.text, 0.05));
      }
      let action = Action::Row(ListRow {
         key:        node.key,
         on_event:   Arc::clone(self.on_event),
         is_pressed: item.pressable,
         menu:       item.menu.clone(),
         profile:    item.profile,
      });
      actions::listen(&mut row, action, &ROW);
      Some(row)
   }
}

impl Canvas {
   fn lead(&self, lead: &Lead) -> Option<RawDiv> {
      const DOT: f32 = 10.0;
      const PICTURE: f32 = 24.0;
      match lead {
         Lead::Dot(rgb) => Some(self.disc(DOT, opaque(*rgb))),
         Lead::Picture(address) => {
            let mut frame = self.disc(PICTURE, white(0.06));
            if let Some(mut image) = gpui::image_any(address, PICTURE, PICTURE, PICTURE / 2.0) {
               push_any(&mut frame, &mut image);
            }
            Some(frame)
         },
         Lead::Glyph(icon, color) => self.glyph(icon, color.map(opaque)),
      }
   }

   fn disc(&self, side: f32, fill: Hsla) -> RawDiv {
      self.div().styled(|s| {
         rounded_box(s, side, side / 2.0, fill);
         s.shrink(0.0);
      })
   }

   fn glyph(&self, icon: &IconChoice, color: Option<Hsla>) -> Option<RawDiv> {
      const SIDE: f32 = 16.0;
      let color = color.unwrap_or(self.ui.colors.muted);
      let icon = gpui::svg_any(icons::path(icon)?, gpui_px(SIDE), color)?;
      let frame = self.div().styled(|s| {
         s.size([gpui_px(SIDE); 2]);
         s.round(SIDE / 2.0);
         s.shrink(0.0);
      });
      frame.holding(icon)
   }

   fn menu_line(&self, row: &ListRow, at: usize, choice: &RowLook) -> Option<RawDiv> {
      let colors = &self.ui.colors;
      let warning = choice.danger.then_some(colors.bad);
      let words = self.one_line(&choice.label, warning.unwrap_or(colors.text))?;
      let icon = choice.icon.as_ref();
      let line = self.ui.spread_row(8.0).styled(|s| {
         s.size([gpui::W_FULL, gpui_px(MENU_ROW)]);
         s.pad_xy(8.0, 0.0);
         s.round(4.0);
      });
      let mut line = line
         .with(words)
         .with_all(icon.and_then(|icon| self.glyph(icon, warning)));
      let id = format!("velacord-row-menu-{}-{at}", self.number);
      hover_background(&mut line, &id, faded(colors.text, 0.08));
      pressable(&mut line, row.picks(at));
      Some(line)
   }

   pub fn row_menu(&self) -> Option<RawDiv> {
      static AWAY: ClosureTable = listener::<Away>();
      let Menu { row, at, .. } = Menu::over(&mut locked(&MENU), self.number)?;
      let [.., wide, tall] = *locked(&ROOM);
      let [left, top] = menu_place(at, row.menu.len(), [wide, tall]);
      let mut away = self.div().styled(covering);
      block_mouse(&mut away);
      listen(&mut away, &AWAY);
      let fill = color_to_hsla(velacord_palette().raised_back, Some(1.0));
      let card = self.ui.stack(0.0).styled(|s| {
         s.place_at(gpui_px(left), gpui_px(top));
         s.wide(gpui_px(MENU_WIDE));
         s.pad(MENU_PAD);
         s.outline(faded(self.ui.colors.line, 0.6));
         s.round(8.0);
         s.solid_background(fill);
      });
      let mut lines = row.menu.iter().enumerate();
      let mut card = lines.try_fold(card, |card, (at, choice)| {
         Some(card.with(self.menu_line(&row, at, choice)?))
      })?;
      block_mouse(&mut card);
      swallow_presses(&mut card);
      Some(away.with(card))
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_row_menu_stays_inside_the_window() {
      let room = [960.0, 560.0];
      assert_eq!(menu_place([300.0, 200.0], 3, room), [300.0, 200.0]);
      let [left, top] = menu_place([950.0, 555.0], 3, room);
      assert!(left + MENU_WIDE < room[0]);
      assert!(top + 3.0 * MENU_ROW < room[1]);
      assert_eq!(menu_place([10.0, 10.0], 3, [0.0; 2]), [MENU_EDGE; 2]);
   }
}
