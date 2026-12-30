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
   LookOfRow,
   NodeOnPage,
   PageTouch,
   Person,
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
      eat_presses,
      listen,
      listener,
   },
   redraw::redraw_overlays,
   spec::{
      OnEvent,
      WhenPressed,
   },
   stage,
   tree::Tree,
   work::do_for_page,
};
use crate::{
   gpui::{
      self,
      BareBox,
      ClosureTable,
      append_any,
      chrome::{
         Hsla,
         faded,
      },
      gpui_px,
      ground_on_hover,
   },
   icons,
   mana_theme::{
      color_as_hsla,
      velacord_palette,
   },
   switches::locked,
};

#[derive(Clone)]
pub struct LineInList {
   key:        u32,
   on_event:   OnEvent,
   is_pressed: bool,
   menu:       Vec<LookOfRow>,
   profile:    Option<Person>,
}

#[derive(Clone)]
struct Menu {
   row:    LineInList,
   at:     [f32; 2],
   window: u64,
}

static MENU: Mutex<Option<Menu>> = Mutex::new(None);
static ROOM: Mutex<[f32; 4]> = Mutex::new([0.0; 4]);

const MENU_WIDE: f32 = 208.0;
const LINE_OF_MENU: f32 = 34.0;
const INSET_OF_MENU: f32 = 6.0;
const MENU_EDGE: f32 = 8.0;

pub fn room_is(bounds: [f32; 4]) {
   *locked(&ROOM) = bounds;
}

pub fn shut_menu() -> bool {
   let was_open = locked(&MENU).take().is_some();
   if was_open {
      redraw_overlays();
   }
   was_open
}

fn spot_for_menu(at: [f32; 2], rows: usize, room: [f32; 2]) -> [f32; 2] {
   let rows = f32::from(u16::try_from(rows).unwrap_or(u16::MAX));
   let size = [MENU_WIDE, rows.mul_add(LINE_OF_MENU, INSET_OF_MENU * 2.0)];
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
            redraw_overlays();
         }
      } else if press.is_left() {
         row.press(press);
      }
   }
}

impl Hears for Away {
   fn hear(press: &Press) {
      if press.is_hit() {
         shut_menu();
         press.stop();
      }
   }
}

impl LineInList {
   fn press(self, press: &Press) {
      if let Some((person, bounds)) = self.profile.zip(press.bounds()) {
         let (window, app) = (press.window.cast_mut(), press.app.cast());
         unsafe { crate::profile_card::open(person, bounds, window, app) };
      }
      if self.is_pressed {
         do_for_page(move || (self.on_event)(PageTouch::Pressed(self.key)));
      }
   }

   fn picks(&self, at: usize) -> WhenPressed {
      let (on_event, key) = (Arc::clone(&self.on_event), self.key);
      Arc::new(move || {
         shut_menu();
         on_event(PageTouch::Typed(key, at.to_string()));
      })
   }
}

impl Tree<'_> {
   pub fn list_item(&self, node: &NodeOnPage, item: &ListItem) -> Option<BareBox> {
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
         s.inset_both(if reacts { 8.0 } else { 4.0 }, down);
         s.round(6.0);
         if item.active {
            s.plain_ground(faded(colors.text, 0.1));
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
         ground_on_hover(&mut row, &self.id(node), faded(colors.text, 0.05));
      }
      let action = Action::Row(LineInList {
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
   fn lead(&self, lead: &Lead) -> Option<BareBox> {
      const DOT: f32 = 10.0;
      const PICTURE: f32 = 24.0;
      match lead {
         Lead::Dot(rgb) => Some(self.disc(DOT, opaque(*rgb))),
         Lead::Picture(address) => {
            let mut frame = self.disc(PICTURE, white(0.06));
            if let Some(mut image) = gpui::picture_as_any(address, PICTURE, PICTURE, PICTURE / 2.0)
            {
               append_any(&mut frame, &mut image);
            }
            Some(frame)
         },
         Lead::Glyph(icon, color) => self.glyph(icon, color.map(opaque)),
      }
   }

   fn disc(&self, side: f32, fill: Hsla) -> BareBox {
      self.div().styled(|s| {
         rounded_box(s, side, side / 2.0, fill);
         s.shrink(0.0);
      })
   }

   fn glyph(&self, icon: &IconChoice, color: Option<Hsla>) -> Option<BareBox> {
      const SIDE: f32 = 16.0;
      let color = color.unwrap_or(self.ui.colors.muted);
      let icon = gpui::svg_as_any(icons::path(icon)?, gpui_px(SIDE), color)?;
      let frame = self.div().styled(|s| {
         s.size([gpui_px(SIDE); 2]);
         s.round(SIDE / 2.0);
         s.shrink(0.0);
      });
      frame.holding(icon)
   }

   fn menu_line(&self, row: &LineInList, at: usize, choice: &LookOfRow) -> Option<BareBox> {
      let colors = &self.ui.colors;
      let warning = choice.danger.then_some(colors.bad);
      let words = self.one_line(&choice.label, warning.unwrap_or(colors.text))?;
      let icon = choice.icon.as_ref();
      let line = self.ui.spread_row(8.0).styled(|s| {
         s.size([gpui::FULL_WIDTH, gpui_px(LINE_OF_MENU)]);
         s.inset_both(8.0, 0.0);
         s.round(4.0);
      });
      let mut line = line
         .with(words)
         .with_all(icon.and_then(|icon| self.glyph(icon, warning)));
      let id = format!("velacord-row-menu-{}-{at}", self.number);
      ground_on_hover(&mut line, &id, faded(colors.text, 0.08));
      pressable(&mut line, row.picks(at));
      Some(line)
   }

   pub fn row_menu(&self) -> Option<BareBox> {
      static AWAY: ClosureTable = listener::<Away>();
      let Menu { row, at, .. } = Menu::over(&mut locked(&MENU), self.number)?;
      let [.., wide, tall] = *locked(&ROOM);
      let [left, top] = spot_for_menu(at, row.menu.len(), [wide, tall]);
      let mut away = self.div().styled(covering);
      block_mouse(&mut away);
      listen(&mut away, &AWAY);
      let fill = faded(color_as_hsla(velacord_palette().raised_back), 1.0);
      let card = self.ui.stack(0.0).styled(|s| {
         s.place_at(gpui_px(left), gpui_px(top));
         s.wide(gpui_px(MENU_WIDE));
         s.pad(INSET_OF_MENU);
         s.outline(faded(self.ui.colors.line, 0.6));
         s.round(8.0);
         s.plain_ground(fill);
      });
      let mut lines = row.menu.iter().enumerate();
      let mut card = lines.try_fold(card, |card, (at, choice)| {
         Some(card.with(self.menu_line(&row, at, choice)?))
      })?;
      block_mouse(&mut card);
      eat_presses(&mut card);
      Some(away.with(card))
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_row_menu_stays_inside_the_window() {
      let room = [960.0, 560.0];
      assert_eq!(spot_for_menu([300.0, 200.0], 3, room), [300.0, 200.0]);
      let [left, top] = spot_for_menu([950.0, 555.0], 3, room);
      assert!(left + MENU_WIDE < room[0]);
      assert!(top + 3.0 * LINE_OF_MENU < room[1]);
      assert_eq!(spot_for_menu([10.0, 10.0], 3, [0.0; 2]), [MENU_EDGE; 2]);
   }
}
