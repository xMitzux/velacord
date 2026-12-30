use super::{
   Button,
   PANELS,
   Panel,
   Progress,
   Shown,
};
use crate::{
   composer::buttons::account_row,
   gpui::{
      self,
      BareBox,
      FULL_WIDTH,
      RawElement,
      chrome::faded,
      gpui_px,
      gpui_rems,
   },
   mana_theme::{
      color_as_hsla,
      velacord_palette,
   },
   modal,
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
      around,
      holding,
      styled,
   },
   switches::locked,
};

type Hsla = [f32; 4];

const HIDDEN: u8 = 2;
const ONE_LINE: u8 = 1;
const PICTURE: f32 = 38.0;
const TITLE: f32 = 20.0;
const GAP: f32 = 4.0;
const PROGRESS: f32 = 14.0;

static PRESSES: Presses = Presses::new("velacord-user-panel");

struct Press;

impl WhenPressed for Press {
   fn press(held: u64) {
      PRESSES.send(held);
   }
}

struct Colors {
   line:   Hsla,
   icon:   Hsla,
   accent: Hsla,
   muted:  Hsla,
}

impl Colors {
   fn now() -> Self {
      let palette = velacord_palette();
      Self {
         line:   color_as_hsla(palette.border),
         icon:   color_as_hsla(palette.icon),
         accent: color_as_hsla(palette.accent),
         muted:  color_as_hsla(palette.quiet_text),
      }
   }
}

pub fn cards() -> Vec<BareBox> {
   let colors = Colors::now();
   let now = gpui::millis_now();
   let panels = locked(&PANELS);
   panels
      .iter()
      .filter_map(|shown| card(shown, &colors, now))
      .collect()
}

pub fn account_strip() -> Option<BareBox> {
   const SIDES: f32 = 10.0;

   let row = account_row()?;
   let mut strip = styled(gpui::line_up(0.0, false)?, |style| {
      let padding = style.at.padding;
      style.lengths(&[padding[RIGHT], padding[LEFT]], gpui_px(SIDES));
      style.float(style.at.flex.shrink, 0.0);
      style.set(style.at.flex.align, CENTERED_ITEMS);
   });
   modal::block_mouse(&mut strip);
   let strip = gpui::append_box(strip, row);
   Some(gpui::append_box(fixed()?, strip))
}

fn fixed() -> Option<BareBox> {
   let fixed = styled(gpui::pile_up(0.0)?, |style| {
      style.float(style.at.flex.shrink, 0.0);
   });
   Some(fixed)
}

fn height(panel: &Panel) -> f32 {
   const SUBTITLE: f32 = 18.0;
   const BUTTONS: f32 = 22.0;

   let further = |text: &str, line: f32| {
      let lines = u16::try_from(text.matches('\n').count()).unwrap_or(u16::MAX);
      f32::from(lines) * line
   };
   let usual = if panel.is_one_line() {
      TITLE + 10.0
   } else {
      PICTURE + 16.0
   };
   let parts = [
      usual,
      further(&panel.title, TITLE),
      further(&panel.subtitle, SUBTITLE),
      if panel.progress.is_some() {
         GAP + PROGRESS
      } else {
         0.0
      },
      if panel.buttons.is_empty() {
         0.0
      } else {
         GAP + BUTTONS
      },
   ];
   parts.into_iter().sum()
}

fn card(shown: &Shown, colors: &Colors, now: u64) -> Option<BareBox> {
   const SIDES: f32 = 14.0;

   let panel = &shown.panel;
   let card = styled(gpui::pile_up(GAP)?, |style| {
      let above = if panel.subtitle.is_empty() { 5.0 } else { 8.0 };
      let padding = style.at.padding;
      style.lengths(&[padding[TOP], padding[BOTTOM]], gpui_px(above));
      style.lengths(&[padding[RIGHT], padding[LEFT]], gpui_px(SIDES));
      style.length(style.at.size[WIDE], FULL_WIDTH);
      style.length(style.at.size[TALL], gpui_px(height(panel)));
      style.float(style.at.flex.shrink, 0.0);
      style.set(style.at.overflow.x, HIDDEN);
      style.set(style.at.text.wrap, ONE_LINE);
   });
   let mut card = gpui::append_box(card, heading(panel)?);
   if let Some(progress) = &panel.progress {
      let value = shown.value(progress, now);
      card = gpui::append_box(card, bar(value, progress, colors)?);
   }
   if !panel.buttons.is_empty() {
      let row = styled(gpui::line_up(0.0, true)?, |style| {
         style.length(style.at.size[WIDE], FULL_WIDTH);
         style.set(style.at.flex.align, CENTERED_ITEMS);
      });
      let buttons = panel
         .buttons
         .iter()
         .filter_map(|button| cell(button, colors));
      card = gpui::append_box(card, holding(row, buttons));
   }
   Some(gpui::append_box(fixed()?, card))
}

fn text(text: &str, size: f32, line: f32, color: Option<Hsla>) -> Option<BareBox> {
   let words = styled(gpui::bare_box()?, |style| {
      style.length(style.at.text.size, gpui_px(size));
      style.length(style.at.text.height_of_line, gpui_px(line));
      if let Some(color) = color {
         style.hsla(style.at.text.color, color);
      }
   });
   around(words, gpui::words_as_any(text)?)
}

fn heading(panel: &Panel) -> Option<BareBox> {
   const BESIDE: f32 = 8.0;
   const CORNERS: f32 = 8.0;

   let words = if panel.is_one_line() {
      styled(text(&panel.title, 13.0, TITLE, None)?, |style| {
         style.set(style.at.text.wrap, ONE_LINE);
      })
   } else {
      gpui::block_of_text(&panel.title, &panel.subtitle)?
   };
   let Some(url) = &panel.image else {
      return Some(words);
   };
   let row = styled(gpui::line_up(BESIDE, false)?, |style| {
      style.length(style.at.size[WIDE], FULL_WIDTH);
   });
   let picture = gpui::picture_as_any(url, PICTURE, PICTURE, CORNERS);
   let picture = picture.and_then(|picture| framed(picture, CORNERS));
   Some(holding(row, picture.into_iter().chain([words])))
}

fn framed(picture: RawElement, corners: f32) -> Option<BareBox> {
   let frame = styled(gpui::bare_box()?, |style| {
      style.lengths(&style.at.size, gpui_px(PICTURE));
      style.lengths(&style.at.border.corners, gpui_px(corners));
      style.float(style.at.flex.shrink, 0.0);
      style.set(style.at.overflow.x, HIDDEN);
   });
   around(frame, picture)
}

fn bar(value: f32, progress: &Progress, colors: &Colors) -> Option<BareBox> {
   const BESIDE: f32 = 6.0;
   const THICK: f32 = 4.0;
   const TRACK: f32 = 0.45;

   let time = |clock: &str| {
      let time = text(clock, 10.5, PROGRESS, Some(colors.muted))?;
      Some(styled(time, |style| {
         style.float(style.at.flex.shrink, 0.0);
      }))
   };
   let line = |width: u64, color: Hsla| {
      Some(styled(gpui::bare_box()?, |style| {
         style.length(style.at.size[WIDE], width);
         style.length(style.at.size[TALL], gpui_px(THICK));
         style.lengths(&style.at.border.corners, gpui_px(THICK / 2.0));
         style.plain_ground(color);
      }))
   };
   let track = styled(line(FULL_WIDTH, faded(colors.line, TRACK))?, |style| {
      style.float(style.at.flex.shrink, 1.0);
   });
   let done = line(gpui::share_done(value), colors.accent)?;
   let row = styled(gpui::line_up(BESIDE, false)?, |style| {
      style.length(style.at.size[WIDE], FULL_WIDTH);
      style.length(style.at.size[TALL], gpui_px(PROGRESS));
      style.set(style.at.flex.align, CENTERED_ITEMS);
   });
   Some(holding(row, [
      time(&progress.start)?,
      gpui::append_box(track, done),
      time(&progress.end)?,
   ]))
}

const fn brighter([hue, saturation, lightness, alpha]: Hsla) -> Hsla {
   const BRIGHTER: f32 = 0.08;

   [hue, saturation, (lightness + BRIGHTER).min(1.0), alpha]
}

fn cell(button: &Button, colors: &Colors) -> Option<BareBox> {
   const WHITE: Hsla = [0.0, 0.0, 1.0, 1.0];
   const ROUND: f32 = 999.0;
   const ICON: f32 = 1.0;
   const BEHIND_WORD: f32 = 0.1;
   const BEHIND_HOVERED: f32 = 0.22;

   let is_main = matches!(button.label.as_str(), "Play" | "Pause");
   let color = match button.active {
      _ if is_main => WHITE,
      true => colors.accent,
      false => colors.icon,
   };
   let mut cell = styled(gpui::line_up(0.0, false)?, |style| {
      style.set(style.at.flex.align, CENTERED_ITEMS);
      style.set(style.at.cursor, POINTING_HAND);
      style.lengths(&style.at.border.corners, gpui_px(ROUND));
      style.lengths(&style.at.padding, gpui_px(if is_main { 5.0 } else { 4.0 }));
      if is_main {
         style.plain_ground(colors.accent);
      } else if button.icon.is_none() {
         let padding = style.at.padding;
         style.lengths(&[padding[RIGHT], padding[LEFT]], gpui_px(10.0));
         style.plain_ground(faded(color, BEHIND_WORD));
      }
   });
   let hovered = if is_main {
      brighter(colors.accent)
   } else {
      faded(colors.accent, BEHIND_HOVERED)
   };
   let name = format!("velacord-panel-button-{}", button.id);
   gpui::ground_on_hover(&mut cell, &name, hovered);

   let icon = button
      .icon
      .and_then(|icon| gpui::svg_as_any(icon, gpui_rems(ICON), color));
   let mut cell = match icon {
      Some(icon) => around(cell, icon)?,
      None => gpui::append_box(cell, text(&button.label, 13.0, 18.0, Some(color))?),
   };
   presses::listen::<Press>(&mut cell, button.id);
   Some(cell)
}

#[cfg(test)]
mod tests {
   use super::{
      super::tests::{
         button,
         panel,
         progress,
      },
      *,
   };

   #[test]
   fn a_color_gets_no_brighter_than_white() {
      assert_eq!(brighter([0.5, 0.4, 0.5, 0.3]), [0.5, 0.4, 0.58, 0.3]);
      assert_eq!(brighter([0.5, 0.4, 0.97, 1.0]), [0.5, 0.4, 1.0, 1.0]);
   }

   #[test]
   #[expect(clippy::float_cmp, reason = "the heights are whole numbers")]
   fn a_card_grows_with_what_it_shows() {
      assert_eq!(height(&panel(1)), 30.0);

      let with_subtitle = || {
         Panel {
            subtitle: "Artist".to_owned(),
            ..panel(1)
         }
      };
      assert_eq!(height(&with_subtitle()), 54.0);
      let with_image = Panel {
         image: Some("https://a/cover.png".to_owned()),
         ..panel(1)
      };
      assert_eq!(height(&with_image), 54.0);
      let lines = Panel {
         title: "one\ntwo".to_owned(),
         subtitle: "a\nb\nc".to_owned(),
         ..panel(1)
      };
      assert_eq!(height(&lines), 54.0 + 20.0 + 36.0);
      let full = Panel {
         buttons: vec![button("Pause")],
         progress: Some(progress(0.5, "3:20")),
         ..with_subtitle()
      };
      assert_eq!(height(&full), 54.0 + 18.0 + 26.0);
   }
}
