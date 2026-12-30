use std::ffi::c_void;

use super::{
   actions::{
      Action,
      CLICKED,
   },
   images,
   spec::{
      DialogButton,
      ModalRow,
   },
   windows::Windows,
};
use crate::gpui::{
   self,
   BareBox,
   BareButton,
   ButtonHeight,
   ClosureTable,
   FULL_WIDTH,
   Handler,
   RawElement,
   Style,
   TextRef,
   argb_as_hsla,
   chrome::{
      Hsla,
      Ui,
      faded,
   },
   gpui_px,
   hosted,
   style::{
      ABSOLUTE,
      HIDDEN,
      NO_WRAP_TEXT,
   },
};

pub const SCROLL: u8 = 3;
pub const NO_WRAP: u8 = 0;

const MONO: &str = "gg sans mono";

pub struct Canvas {
   pub ui:      Ui,
   pub windows: &'static Windows,
   pub window:  *mut c_void,
   pub app:     *mut c_void,
   pub number:  u64,
}

pub const fn white(alpha: f32) -> Hsla {
   [0.0, 0.0, 1.0, alpha]
}

pub const fn black(alpha: f32) -> Hsla {
   [0.0, 0.0, 0.0, alpha]
}

pub fn opaque(rgb: u32) -> Hsla {
   argb_as_hsla(0xFF00_0000 | rgb)
}

pub fn pixels(length: u32) -> f32 {
   f32::from(u16::try_from(length).unwrap_or(u16::MAX))
}

pub fn full(s: &Style) {
   s.wide(FULL_WIDTH);
}

pub fn covering(s: &Style) {
   s.set(s.at.position, ABSOLUTE);
   s.lengths(&s.at.inset, gpui_px(0.0));
   s.size([FULL_WIDTH; 2]);
}

pub fn rounded_box(s: &Style, side: f32, round: f32, fill: Hsla) {
   s.size([gpui_px(side); 2]);
   s.round(round);
   s.plain_ground(fill);
}

pub fn plate(s: &Style, line: Hsla, fill: Hsla) {
   s.outline(line);
   s.plain_ground(fill);
   s.round(8.0);
   s.wide(FULL_WIDTH);
}

pub fn mono(s: &Style) {
   s.text_that_is_shared(s.at.text.family, TextRef::from_static(MONO));
}

pub fn mono_line(s: &Style) {
   s.length(s.at.text.size, gpui_px(12.5));
   s.length(s.at.text.height_of_line, gpui_px(18.0));
   s.set(s.at.text.wrap, NO_WRAP_TEXT);
   mono(s);
}

impl Canvas {
   pub fn div(&self) -> BareBox {
      self.ui.kit.div()
   }

   pub fn handler(&self, table: &'static ClosureTable, action: Action) -> Handler {
      Handler::new(self.ui.kit, table, action.keep())
   }

   pub fn wide(&self, element: RawElement) -> Option<BareBox> {
      self.div().styled(full).holding(element)
   }

   pub fn beside(&self, element: RawElement) -> Option<BareBox> {
      self.ui.row(0.0).holding(element)
   }

   pub fn line(
      &self,
      text: RawElement,
      color: Option<Hsla>,
      size: f32,
      weight: Option<f32>,
   ) -> Option<BareBox> {
      const SPACE_BETWEEN_LINES: f32 = 5.0;
      let line = self.div().styled(|s| {
         s.length(s.at.text.size, gpui_px(size));
         s.length(
            s.at.text.height_of_line,
            gpui_px(size + SPACE_BETWEEN_LINES),
         );
         if let Some(color) = color {
            s.hsla(s.at.text.color, color);
         }
         s.weight(weight);
      });
      line.holding(text)
   }

   pub fn words(&self, text: &str, color: Option<Hsla>, size: f32) -> Option<BareBox> {
      self.line(self.ui.kit.text(text)?, color, size, None)
   }

   pub fn heavy(&self, text: &str, color: Hsla, size: f32, weight: f32) -> Option<BareBox> {
      self.line(self.ui.kit.text(text)?, Some(color), size, Some(weight))
   }

   pub fn quiet(&self, text: &str, size: f32) -> Option<BareBox> {
      let is_some = !text.is_empty();
      is_some.then(|| self.words(text, Some(self.ui.colors.muted), size))?
   }

   pub fn one_line(&self, text: &str, color: Hsla) -> Option<BareBox> {
      let line = self.words(text, Some(color), 14.0)?;
      Some(line.styled(|s| {
         s.shrinks_to_nothing();
         s.set(s.at.text.wrap, NO_WRAP_TEXT);
         s.set(s.at.overflow.x, HIDDEN);
      }))
   }

   pub fn titled(&self, gap: f32, title: Option<&str>, about: Option<&str>) -> BareBox {
      let title = title.and_then(|title| self.words(title, None, 14.0));
      let about = about.and_then(|about| self.quiet(about, 12.0));
      self.ui.stack(gap).with_all(title).with_all(about)
   }

   pub fn paragraphs(&self, text: &str) -> impl Iterator<Item = BareBox> {
      text.lines().filter_map(|line| self.words(line, None, 13.5))
   }

   pub fn button(&self, id: &str, button: &DialogButton, size: ButtonHeight) -> BareButton {
      let called_on_click = self.handler(&CLICKED, Action::Press(button.on_press.clone()));
      let look = (button.variant(), size);
      self.ui.kit.button(id, &button.label, look, called_on_click)
   }

   pub fn small_buttons(&self, row: BareBox, id: &str, buttons: &[DialogButton]) -> BareBox {
      buttons.iter().enumerate().fold(row, |row, (at, button)| {
         row.with_button(self.button(&format!("{id}-{at}"), button, ButtonHeight::Small))
      })
   }

   pub fn image(&self, address: &str, size: [u32; 2]) -> Option<BareBox> {
      const ROUNDEST: f32 = 10.0;
      let [wide, tall] = size.map(pixels);
      let round = (wide.min(tall) / 5.0).clamp(4.0, ROUNDEST);
      let served = images::served(address);
      let address = served.as_deref().unwrap_or(address);
      self
         .div()
         .holding(gpui::picture_as_any(address, wide, tall, round)?)
   }

   pub fn badges(&self, badges: &[(String, Option<u32>)]) -> Option<BareBox> {
      let mut row = self.ui.wrapping_row(6.0);
      for (text, color) in badges {
         let native = hosted::badge(text, color.map(|rgb| rgb << 8 | 0xFF));
         if native.is_some_and(|mut badge| gpui::append_any(&mut row, &mut badge)) {
            continue;
         }
         let color = color.map(opaque);
         let tint = faded(color.unwrap_or(self.ui.colors.muted), 0.16);
         let pill = self.words(text, color, 12.0).map(|pill| {
            pill.styled(|s| {
               s.plain_ground(tint);
               s.round(6.0);
               s.inset_both(9.0, 3.0);
            })
         });
         row = row.with_all(pill);
      }
      (!badges.is_empty()).then_some(row)
   }

   fn avatar(&self, address: &str) -> Option<BareBox> {
      const SIDE: f32 = 40.0;
      const ROUND: f32 = SIDE / 2.0;
      let image = gpui::picture_as_any(address, SIDE, SIDE, ROUND)?;
      let fill = faded(self.ui.colors.text, 0.06);
      let frame = self.div().styled(|s| {
         rounded_box(s, SIDE, ROUND, fill);
         s.shrink(0.0);
      });
      frame.holding(image)
   }

   pub fn row(&self, row: &ModalRow, id: &str) -> BareBox {
      let colors = &self.ui.colors;
      let words = self
         .ui
         .stack(2.0)
         .styled(|s| s.length(s.at.min_size[0], gpui_px(0.0)))
         .with_all(self.words(&row.title, None, 14.5))
         .with_all(
            row.detail
               .as_deref()
               .and_then(|text| self.quiet(text, 12.5)),
         );
      let lead = self
         .ui
         .row(12.0)
         .styled(Style::shrinks_to_nothing)
         .with_all(
            row.avatar
               .as_deref()
               .and_then(|address| self.avatar(address)),
         )
         .with(words);
      let whole = self.ui.spread_row(12.0).styled(|s| {
         plate(s, faded(colors.line, 0.24), faded(colors.text, 0.03));
         s.inset_both(12.0, 10.0);
      });
      let whole = whole.with(lead);
      if row.buttons.is_empty() {
         return whole;
      }
      let buttons = self.ui.row(8.0).styled(|s| s.shrink(0.0));
      whole.with(self.small_buttons(buttons, id, &row.buttons))
   }
}
