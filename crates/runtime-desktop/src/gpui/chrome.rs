use super::{
   actions::{
      ACTIONS,
      Action,
      CHOSEN,
      CLICKED,
      OnClick,
      OnTurn,
      TURNED,
   },
   hosted,
   pictures::svg_any,
   raw::{
      Handler,
      RawAnyElement,
      RawButton,
      RawDiv,
      RcFnVtbl,
      fraction,
      gpui_px,
      zoomed,
   },
   select::native_select,
   style::WRAP,
   toolkit::{
      BtnSize,
      BtnVariant,
      Toolkit,
      toolkit,
   },
   view,
};
use crate::mana_theme::{
   color_to_hsla,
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
      let hsla = |color| color_to_hsla(color, None);
      Self {
         text:   hsla(now.text),
         muted:  hsla(now.text_muted),
         accent: hsla(now.accent),
         bad:    hsla(now.danger),
         good:   hsla(now.positive),
         line:   hsla(now.border),
         field:  hsla(now.bg_code),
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
   pub variant: BtnVariant,
   pub size:    BtnSize,
   pub run:     OnClick,
}

impl<'a> Button<'a> {
   const fn new(id: &'a str, label: &'a str, size: BtnSize, run: OnClick) -> Self {
      Self {
         id,
         label,
         variant: BtnVariant::Secondary,
         size,
         run,
      }
   }

   pub const fn small(id: &'a str, label: &'a str, run: OnClick) -> Self {
      Self::new(id, label, BtnSize::Small, run)
   }

   pub const fn medium(id: &'a str, label: &'a str, run: OnClick) -> Self {
      Self::new(id, label, BtnSize::Medium, run)
   }

   pub const fn critical(mut self) -> Self {
      self.variant = BtnVariant::Critical;
      self
   }

   pub const fn primary(self) -> Self {
      self.primary_if(true)
   }

   pub const fn primary_if(mut self, primary: bool) -> Self {
      if primary {
         self.variant = BtnVariant::Primary;
      }
      self
   }
}

type NewChoice = fn(&str, &[&str], Option<usize>, *const RcFnVtbl, u64) -> Option<RawAnyElement>;

pub struct Choice<'a> {
   pub id:      &'static str,
   pub options: Vec<(&'a str, OnClick)>,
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

   pub fn stack(&self, gap: f32) -> RawDiv {
      self.kit.stacked(gpui_px(gap))
   }

   pub fn row(&self, gap: f32) -> RawDiv {
      self.kit.lined_up(gpui_px(gap), false)
   }

   pub fn spread_row(&self, gap: f32) -> RawDiv {
      self.kit.lined_up(gpui_px(gap), true)
   }

   pub fn wrapping_row(&self, gap: f32) -> RawDiv {
      self.row(gap).styled(|s| s.set(s.at.flex.wrap, WRAP))
   }

   pub fn card(&self, look: &Card) -> RawDiv {
      self.stack(look.gap).styled(|s| {
         s.outline(faded(self.colors.line, look.line));
         s.round(look.round);
         s.pad(look.pad);
      })
   }

   pub fn divider(&self) -> RawDiv {
      self.kit.div().styled(|s| {
         s.length(s.at.border.widths[2], gpui_px(1.0));
         s.length(s.at.size[1], gpui_px(1.0));
         s.hsla(s.at.border.color, faded(self.colors.line, 0.24));
      })
   }

   pub fn text(&self, text: &str, color: Hsla, pixels: f32) -> Option<RawDiv> {
      self.line(text, color, pixels, None)
   }

   pub fn title(&self, text: &str, color: Hsla, pixels: f32) -> Option<RawDiv> {
      self.line(text, color, pixels, SEMI_BOLD)
   }

   pub fn line(&self, text: &str, color: Hsla, pixels: f32, weight: Option<f32>) -> Option<RawDiv> {
      let element = self.kit.text(text)?;
      let line = self.kit.div().styled(|s| {
         s.length(s.at.text.size, self.scaled(pixels));
         s.length(
            s.at.text.line_height,
            self.scaled(pixels + SPACE_BETWEEN_LINES),
         );
         s.hsla(s.at.text.color, color);
         s.weight(weight);
      });
      line.holding(element)
   }

   pub fn titled(&self, title: (&str, f32), about: (&str, Hsla, f32), gap: f32) -> RawDiv {
      let lines = (
         self.title(title.0, self.colors.text, title.1),
         self.text(about.0, about.1, about.2),
      );
      match lines {
         (Some(title), Some(about)) => self.stack(gap).with(title).with(about),
         _ => self.stack(gap).with(self.kit.text_block(title.0, about.0)),
      }
   }

   fn tag(&self, label: &str, text: Hsla, background: Hsla, [x, y]: [f32; 2]) -> Option<RawDiv> {
      let tag = self.text(label, text, 12.0)?;
      Some(tag.styled(|s| {
         s.solid_background(background);
         s.round(6.0);
         s.pad_xy(x, y);
      }))
   }

   pub fn chip(&self, label: &str, tint: Hsla, alpha: f32) -> Option<RawDiv> {
      self.tag(label, tint, faded(tint, alpha), [9.0, 3.0])
   }

   pub fn badge(&self, label: &str, text: Hsla, background: Hsla) -> Option<RawDiv> {
      self.tag(label, text, background, [10.0, 4.0])
   }

   #[cfg(any(windows, target_os = "linux"))]
   pub fn progress_bar(&self, done: f32) -> RawDiv {
      use super::raw::W_FULL;
      const TALL: f32 = 6.0;
      let bar = |wide, color| {
         self.kit.div().styled(|s| {
            s.size([wide, gpui_px(TALL)]);
            s.round(TALL / 2.0);
            s.solid_background(color);
         })
      };
      let filled = bar(fraction(done.clamp(0.0, 1.0)), self.colors.accent);
      bar(W_FULL, faded(self.colors.line, 0.35)).with(filled)
   }

   pub fn button(&self, button: Button<'_>) -> RawButton {
      let number = ACTIONS.keep(Action::Click(button.run));
      let on_click = Handler::new(self.kit, &raw const CLICKED, number);
      let look = (button.variant, button.size);
      self.kit.button(button.id, button.label, look, on_click)
   }

   pub fn buttons<'a>(&self, row: RawDiv, buttons: impl IntoIterator<Item = Button<'a>>) -> RawDiv {
      buttons
         .into_iter()
         .fold(row, |row, button| row.with_button(self.button(button)))
   }

   pub fn tip_button(&self, mut row: RawDiv, button: Button<'_>, tip: &str) -> RawDiv {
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
         && super::push_any(&mut row, &mut tipped)
      {
         return row;
      }
      row.with_button(self.button(again))
   }

   pub fn action_row(&self, title: &str, about: &str, button: Button<'_>) -> RawDiv {
      self.kit.action_row(title, about, self.button(button))
   }

   pub fn switch(
      &self,
      id: &str,
      label: &str,
      about: Option<&str>,
      on: bool,
      run: OnTurn,
   ) -> RawDiv {
      let number = ACTIONS.keep(Action::Turn(run));
      let on_change = Handler::new(self.kit, &raw const TURNED, number);
      self.kit.switch(id, label, about, on, on_change)
   }

   pub fn icon_button(&self, svg: &str, otherwise: &str, run: OnClick) -> Option<RawDiv> {
      let color = self.colors.muted;
      let button = self.kit.flex(self.kit.div()).styled(|s| {
         s.pad(4.0);
         s.round(4.0);
      });
      let icon = crate::icons::register(svg).and_then(|path| svg_any(path, gpui_px(18.0), color));
      let button = match icon {
         Some(icon) => button.holding(icon)?,
         None => button.with(self.text(otherwise, color, 16.0)?),
      };
      Some(button.clickable(run))
   }

   fn native(&self, choice: &Choice<'_>, new: NewChoice) -> Option<RawAnyElement> {
      if !self.kit.holds_elements() {
         return None;
      }
      let (names, runs): (Vec<&str>, Vec<OnClick>) = choice.options.iter().cloned().unzip();
      let number = ACTIONS.keep(Action::Choose(runs.into()));
      new(choice.id, &names, choice.chosen, &raw const CHOSEN, number)
   }

   pub fn segments(&self, choice: &Choice<'_>) -> Option<RawAnyElement> {
      self.native(choice, hosted::segmented)
   }

   pub fn native_choice(&self, choice: &Choice<'_>, wide: u64) -> Option<RawDiv> {
      let select = self.native(choice, native_select)?;
      self.kit.div().styled(|s| s.wide(wide)).holding(select)
   }

   pub fn own_choice(&self, choice: &Choice<'_>) -> (RawDiv, Option<RawDiv>) {
      let is_chosen = |at| choice.chosen == Some(at);
      let options: Vec<(&str, bool)> = choice
         .options
         .iter()
         .enumerate()
         .map(|(at, (name, _))| (*name, is_chosen(at)))
         .collect();
      let shown = choice.chosen.map_or(choice.none, |at| options[at].0);
      let id = choice.id;
      self.dropdown(shown, view::is_open(id), &options, false, |div, at| {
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

   fn input_surface(&self, div: RawDiv) -> RawDiv {
      div.styled(|s| {
         s.outline(faded(self.colors.line, 0.6));
         s.round(8.0);
         s.pad_xy(12.0, 10.0);
         s.solid_background(self.colors.field);
      })
   }

   pub fn dropdown(
      &self,
      shown: &str,
      open: bool,
      options: &[(&str, bool)],
      checks: bool,
      clickable: impl Fn(RawDiv, Option<usize>) -> RawDiv,
   ) -> (RawDiv, Option<RawDiv>) {
      const HALF: u64 = fraction(0.5);
      let Colors {
         text,
         muted,
         accent,
         ..
      } = self.colors;
      let arrow = if open { "\u{25b4}" } else { "\u{25be}" };
      let picker = self
         .input_surface(self.spread_row(8.0))
         .styled(|s| s.wide(HALF))
         .with_all(self.text(shown, text, 15.0))
         .with_all(self.text(arrow, muted, 14.0));
      let picker = clickable(picker, None);
      if !open {
         return (picker, None);
      }
      let menu = self.input_surface(self.stack(2.0)).styled(|s| {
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
            s.pad_xy(10.0, 8.0);
            s.round(6.0);
            if chosen {
               s.solid_background(faded(accent, 0.18));
            }
         });
         Some(clickable(line, Some(at)))
      };
      let options = options.iter().enumerate().filter_map(option);
      (picker, Some(menu.with_all(options)))
   }
}

#[cfg(any(x86_desktop, target_os = "macos"))]
fn with_tip(button: RawDiv, id: &str, tip: &str) -> Option<RawAnyElement> {
   crate::composer::buttons::with_tooltip(button, id, tip)
}

#[cfg(not(any(x86_desktop, target_os = "macos")))]
const fn with_tip(_button: RawDiv, _id: &str, _tip: &str) -> Option<RawAnyElement> {
   None
}
