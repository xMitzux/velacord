use super::{
   actions::{
      ACTIONS,
      Action,
      CHOSEN,
      CLICKED,
      CalledOnClick,
      OnTurn,
      TURNED,
   },
   hosted,
   pictures::svg_as_any,
   raw::{
      BareBox,
      BareButton,
      ClosureTable,
      Handler,
      RawElement,
      gpui_px,
      share_done,
      zoomed,
   },
   select::discords_select,
   style::WRAP,
   toolkit::{
      ButtonHeight,
      ButtonKind,
      Toolkit,
      toolkit,
   },
   view,
};
use crate::mana_theme::{
   color_as_hsla,
   velacord_palette,
};

pub type Hsla = [f32; 4];

pub const SEMI_BOLD: Option<f32> = Some(600.0);
const SPACE_BETWEEN_LINES: f32 = 4.0;

#[derive(Clone, Copy)]
pub struct Colors {
   pub text:   Hsla,
   pub muted:  Hsla,
   pub accent: Hsla,
   pub bad:    Hsla,
   pub good:   Hsla,
   pub line:   Hsla,
   pub field:  Hsla,
}

impl Colors {
   fn now() -> Self {
      let now = velacord_palette();
      Self {
         text:   color_as_hsla(now.text),
         muted:  color_as_hsla(now.quiet_text),
         accent: color_as_hsla(now.accent),
         bad:    color_as_hsla(now.danger),
         good:   color_as_hsla(now.approve),
         line:   color_as_hsla(now.border),
         field:  color_as_hsla(now.code_back),
      }
   }
}

pub const fn faded([hue, strength, light, _]: Hsla, alpha: f32) -> Hsla {
   [hue, strength, light, alpha]
}

pub struct Card {
   pub gap:   f32,
   pub pad:   f32,
   pub round: f32,
   pub line:  f32,
}

pub struct Button<'a> {
   pub id:      &'a str,
   pub label:   &'a str,
   pub variant: ButtonKind,
   pub size:    ButtonHeight,
   pub run:     CalledOnClick,
}

impl<'a> Button<'a> {
   const fn new(id: &'a str, label: &'a str, size: ButtonHeight, run: CalledOnClick) -> Self {
      Self {
         id,
         label,
         variant: ButtonKind::Secondary,
         size,
         run,
      }
   }

   pub const fn small(id: &'a str, label: &'a str, run: CalledOnClick) -> Self {
      Self::new(id, label, ButtonHeight::Small, run)
   }

   pub const fn medium(id: &'a str, label: &'a str, run: CalledOnClick) -> Self {
      Self::new(id, label, ButtonHeight::Medium, run)
   }

   pub const fn critical(mut self) -> Self {
      self.variant = ButtonKind::Critical;
      self
   }

   pub const fn primary(self) -> Self {
      self.primary_if(true)
   }

   pub const fn primary_if(mut self, primary: bool) -> Self {
      if primary {
         self.variant = ButtonKind::Primary;
      }
      self
   }
}

type NewChoice = fn(&str, &[&str], Option<usize>, *const ClosureTable, u64) -> Option<RawElement>;

pub struct Choice<'a> {
   pub id:      &'static str,
   pub options: Vec<(&'a str, CalledOnClick)>,
   pub chosen:  Option<usize>,
   pub none:    &'a str,
}

pub struct Ui {
   pub kit:    &'static Toolkit,
   pub colors: Colors,
   size:       fn(f32) -> u64,
}

impl Ui {
   pub fn new(kit: &'static Toolkit) -> Self {
      Self {
         kit,
         colors: Colors::now(),
         size: gpui_px,
      }
   }

   pub fn with_text() -> Option<Self> {
      let kit = toolkit().filter(|kit| kit.draws_text())?;
      Some(Self::new(kit))
   }

   pub fn following_zoom(&self) -> Self {
      Self {
         size: zoomed,
         ..*self
      }
   }

   pub fn scaled(&self, pixels: f32) -> u64 {
      (self.size)(pixels)
   }

   pub fn stack(&self, gap: f32) -> BareBox {
      self.kit.stacked(gpui_px(gap))
   }

   pub fn row(&self, gap: f32) -> BareBox {
      self.kit.lined_up(gpui_px(gap), false)
   }

   pub fn spread_row(&self, gap: f32) -> BareBox {
      self.kit.lined_up(gpui_px(gap), true)
   }

   pub fn wrapping_row(&self, gap: f32) -> BareBox {
      self.row(gap).styled(|s| s.set(s.at.flex.wrap, WRAP))
   }

   pub fn card(&self, look: &Card) -> BareBox {
      self.framed(self.stack(look.gap), look)
   }

   pub fn framed(&self, div: BareBox, look: &Card) -> BareBox {
      div.styled(|s| {
         s.outline(faded(self.colors.line, look.line));
         s.round(look.round);
         s.pad(look.pad);
      })
   }

   pub fn divider(&self) -> BareBox {
      self.kit.div().styled(|s| {
         s.length(s.at.border.widths[2], gpui_px(1.0));
         s.length(s.at.size[1], gpui_px(1.0));
         s.hsla(s.at.border.color, faded(self.colors.line, 0.24));
      })
   }

   pub fn text(&self, text: &str, color: Hsla, pixels: f32) -> Option<BareBox> {
      self.line(text, color, pixels, None)
   }

   pub fn title(&self, text: &str, color: Hsla, pixels: f32) -> Option<BareBox> {
      self.line(text, color, pixels, SEMI_BOLD)
   }

   pub fn line(
      &self,
      text: &str,
      color: Hsla,
      pixels: f32,
      weight: Option<f32>,
   ) -> Option<BareBox> {
      let element = self.kit.text(text)?;
      let line = self.kit.div().styled(|s| {
         s.length(s.at.text.size, self.scaled(pixels));
         s.length(
            s.at.text.height_of_line,
            self.scaled(pixels + SPACE_BETWEEN_LINES),
         );
         s.hsla(s.at.text.color, color);
         s.weight(weight);
      });
      line.holding(element)
   }

   pub fn titled(&self, title: (&str, f32), about: (&str, Hsla, f32), gap: f32) -> BareBox {
      let lines = (
         self.title(title.0, self.colors.text, title.1),
         self.text(about.0, about.1, about.2),
      );
      match lines {
         (Some(title), Some(about)) => self.stack(gap).with(title).with(about),
         _ => {
            self
               .stack(gap)
               .with(self.kit.block_of_text(title.0, about.0))
         },
      }
   }

   fn tag(&self, label: &str, text: Hsla, background: Hsla, [x, y]: [f32; 2]) -> Option<BareBox> {
      let tag = self.text(label, text, 12.0)?;
      Some(tag.styled(|s| {
         s.plain_ground(background);
         s.round(6.0);
         s.inset_both(x, y);
      }))
   }

   pub fn chip(&self, label: &str, tint: Hsla, alpha: f32) -> Option<BareBox> {
      self.tag(label, tint, faded(tint, alpha), [9.0, 3.0])
   }

   pub fn badge(&self, label: &str, text: Hsla, background: Hsla) -> Option<BareBox> {
      self.tag(label, text, background, [10.0, 4.0])
   }

   #[cfg(any(windows, target_os = "linux"))]
   pub fn bar_of_progress(&self, done: f32) -> BareBox {
      use super::raw::FULL_WIDTH;
      const TALL: f32 = 6.0;
      let bar = |wide, color| {
         self.kit.div().styled(|s| {
            s.size([wide, gpui_px(TALL)]);
            s.round(TALL / 2.0);
            s.plain_ground(color);
         })
      };
      let filled = bar(share_done(done.clamp(0.0, 1.0)), self.colors.accent);
      bar(FULL_WIDTH, faded(self.colors.line, 0.35)).with(filled)
   }

   pub fn button(&self, button: Button<'_>) -> BareButton {
      let number = ACTIONS.keep(Action::Click(button.run));
      let called_on_click = Handler::new(self.kit, &raw const CLICKED, number);
      let look = (button.variant, button.size);
      self
         .kit
         .button(button.id, button.label, look, called_on_click)
   }

   pub fn buttons<'a>(
      &self,
      row: BareBox,
      buttons: impl IntoIterator<Item = Button<'a>>,
   ) -> BareBox {
      buttons
         .into_iter()
         .fold(row, |row, button| row.with_button(self.button(button)))
   }

   pub fn tip_button(&self, mut row: BareBox, button: Button<'_>, tip: &str) -> BareBox {
      let again = Button {
         run: button.run.clone(),
         ..button
      };
      let id = button.id;
      let cell = self
         .kit
         .flex(self.kit.div())
         .with_button(self.button(button));
      let tipped = with_tip(cell, &format!("{id}-tip"), tip);
      if let Some(mut tipped) = tipped
         && super::append_any(&mut row, &mut tipped)
      {
         return row;
      }
      row.with_button(self.button(again))
   }

   pub fn row_with_action(&self, title: &str, about: &str, button: Button<'_>) -> BareBox {
      self.kit.row_with_action(title, about, self.button(button))
   }

   pub fn switch(
      &self,
      id: &str,
      label: &str,
      about: Option<&str>,
      on: bool,
      run: OnTurn,
   ) -> BareBox {
      let number = ACTIONS.keep(Action::Turn(run));
      let on_change = Handler::new(self.kit, &raw const TURNED, number);
      self.kit.switch(id, label, about, on, on_change)
   }

   pub fn button_with_icon(
      &self,
      svg: &str,
      otherwise: &str,
      run: CalledOnClick,
   ) -> Option<BareBox> {
      let color = self.colors.muted;
      let button = self.kit.flex(self.kit.div()).styled(|s| {
         s.pad(4.0);
         s.round(4.0);
      });
      let icon =
         crate::icons::register(svg).and_then(|path| svg_as_any(path, gpui_px(18.0), color));
      let button = match icon {
         Some(icon) => button.holding(icon)?,
         None => button.with(self.text(otherwise, color, 16.0)?),
      };
      Some(button.clickable(run))
   }

   fn native(&self, choice: &Choice<'_>, new: NewChoice) -> Option<RawElement> {
      if !self.kit.holds_elements() {
         return None;
      }
      let (names, runs): (Vec<&str>, Vec<CalledOnClick>) = choice.options.iter().cloned().unzip();
      let number = ACTIONS.keep(Action::Choose(runs.into()));
      new(choice.id, &names, choice.chosen, &raw const CHOSEN, number)
   }

   pub fn segments(&self, choice: &Choice<'_>) -> Option<RawElement> {
      self.native(choice, hosted::segmented)
   }

   pub fn native_choice(&self, choice: &Choice<'_>, wide: u64) -> Option<BareBox> {
      let select = self.native(choice, discords_select)?;
      self.kit.div().styled(|s| s.wide(wide)).holding(select)
   }

   pub fn own_choice(&self, choice: &Choice<'_>) -> (BareBox, Option<BareBox>) {
      let is_chosen = |at| choice.chosen == Some(at);
      let options: Vec<(&str, bool)> = choice
         .options
         .iter()
         .enumerate()
         .map(|(at, (name, _))| (*name, is_chosen(at)))
         .collect();
      let shown = choice.chosen.map_or(choice.none, |at| options[at].0);
      let id = choice.id;
      self.dropdown((shown, view::is_open(id), false), &options, |div, at| {
         let run = at.map(|at| choice.options[at].1.clone());
         div.clickable(std::sync::Arc::new(move |click| {
            match &run {
               Some(run) => {
                  view::close(id);
                  run(click);
               },
               None => view::turn(id),
            }
         }))
      })
   }

   fn field_ground(&self, div: BareBox) -> BareBox {
      div.styled(|s| {
         s.outline(faded(self.colors.line, 0.6));
         s.round(8.0);
         s.inset_both(12.0, 10.0);
         s.plain_ground(self.colors.field);
      })
   }

   pub fn dropdown(
      &self,
      (shown, open, checks): (&str, bool, bool),
      options: &[(&str, bool)],
      clickable: impl Fn(BareBox, Option<usize>) -> BareBox,
   ) -> (BareBox, Option<BareBox>) {
      const HALF: u64 = share_done(0.5);
      let Colors {
         text,
         muted,
         accent,
         ..
      } = self.colors;
      let arrow = if open { "\u{25b4}" } else { "\u{25be}" };
      let picker = self
         .field_ground(self.spread_row(8.0))
         .styled(|s| s.wide(HALF))
         .with_all(self.text(shown, text, 15.0))
         .with_all(self.text(arrow, muted, 14.0));
      let picker = clickable(picker, None);
      if !open {
         return (picker, None);
      }
      let menu = self.field_ground(self.stack(2.0)).styled(|s| {
         s.pad(4.0);
         s.wide(HALF);
      });
      let option = |(at, &(name, chosen)): (usize, &(&str, bool))| {
         let line = self.text(name, if chosen { text } else { muted }, 14.0)?;
         let line = if checks {
            let check = chosen.then(|| self.text("\u{2713}", accent, 14.0));
            self.spread_row(8.0).with(line).with_all(check.flatten())
         } else {
            line
         };
         let line = line.styled(|s| {
            s.inset_both(10.0, 8.0);
            s.round(6.0);
            if chosen {
               s.plain_ground(faded(accent, 0.18));
            }
         });
         Some(clickable(line, Some(at)))
      };
      let options = options.iter().enumerate().filter_map(option);
      (picker, Some(menu.with_all(options)))
   }
}

#[cfg(any(x86_desktop, target_os = "macos"))]
fn with_tip(button: BareBox, id: &str, tip: &str) -> Option<RawElement> {
   crate::composer::buttons::add_tooltip(button, id, tip)
}

#[cfg(not(any(x86_desktop, target_os = "macos")))]
const fn with_tip(_button: BareBox, _id: &str, _tip: &str) -> Option<RawElement> {
   None
}
