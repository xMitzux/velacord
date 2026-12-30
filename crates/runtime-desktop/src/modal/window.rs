use std::{
   ffi::c_void,
   iter,
};

use phoenix_runtime::DialogSize;

use super::{
   actions::{
      self,
      Action,
      CLICKED,
      CLOSED,
   },
   fields::{
      FORM,
      Shape,
   },
   form::{
      self,
      Form,
      Status,
   },
   list,
   parts::{
      Canvas,
      black,
      covering,
      full,
   },
   press::{
      CAPTURING,
      Hears,
      Press,
      block_mouse,
      listen,
      listener,
   },
   redraw::draw_next_frame,
   spec::{
      DialogSection,
      PageDialogSpec,
   },
   stage::{
      self,
      Content,
      Frame,
   },
   windows::{
      WINDOWS,
      scaled,
      scales,
   },
};
use crate::{
   gpui::{
      BareBox,
      BareButton,
      ButtonHeight,
      ButtonKind,
      ClosureTable,
      Handler,
      RawElement,
      chrome::Ui,
      style::{
         CENTERED_ITEMS,
         END_PACKED,
         FLEX_DISPLAY,
         STRETCHED_ITEMS,
      },
      toolkit,
   },
   switches::Flag,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Size {
   Small,
   Medium,
   Large,
   Side,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WayOut {
   Cancel,
   Close,
}

fn way_out(spec: &PageDialogSpec) -> Option<WayOut> {
   match spec.dialog() {
      None if spec.footer().any(|button| button.primary) => Some(WayOut::Cancel),
      None => Some(WayOut::Close),
      Some((DialogSize::Side, _)) => None,
      Some(_) => spec.footer().next().is_none().then_some(WayOut::Close),
   }
}

impl Size {
   pub const fn scale(self) -> u8 {
      match self {
         Self::Small => 1,
         Self::Medium | Self::Side => 2,
         Self::Large => 3,
      }
   }
}

impl From<DialogSize> for Size {
   fn from(size: DialogSize) -> Self {
      match size {
         DialogSize::Small => Self::Small,
         DialogSize::Medium => Self::Medium,
         DialogSize::Large => Self::Large,
         DialogSize::Side => Self::Side,
      }
   }
}

pub struct Dialog<'a> {
   pub title:    &'a str,
   pub subtitle: Option<&'a str>,
   pub size:     Size,
   pub body:     BareBox,
   pub footer:   Vec<BareButton>,
}

static IN_CARD: Flag = Flag::off();

struct Scrim;
struct Card;

impl Hears for Scrim {
   fn hear(press: &Press) {
      if press.phase == CAPTURING {
         IN_CARD.turn(false);
         if let Some(bounds) = press.bounds() {
            list::room_is(bounds);
         }
      } else if press.is_hit() && press.stop() && !IN_CARD.turn(false) {
         stage::close_open();
      }
   }
}

impl Hears for Card {
   fn hear(press: &Press) {
      if press.is_hit() {
         IN_CARD.turn(true);
      }
   }
}

impl Canvas {
   fn footer_button(
      &self,
      id: &str,
      label: &str,
      variant: ButtonKind,
      action: Action,
   ) -> BareButton {
      let called_on_click = self.handler(&CLICKED, action);
      self
         .ui
         .kit
         .button(id, label, (variant, ButtonHeight::Medium), called_on_click)
   }

   fn page<'a>(&self, spec: &'a PageDialogSpec) -> Dialog<'a> {
      let frame = spec.dialog();
      let has_way_out = |way| way_out(spec) == Some(way);
      let close = |label| {
         let id = "velacord-modal-close";
         self.footer_button(id, label, ButtonKind::Secondary, Action::close())
      };
      let own = spec.footer().enumerate().map(|(at, button)| {
         let id = format!("velacord-page-footer-{at}");
         self.button(&id, button, ButtonHeight::Medium)
      });
      let (size, subtitle) = frame.unwrap_or((DialogSize::Large, None));
      Dialog {
         title: &spec.title,
         subtitle,
         size: size.into(),
         body: self.body(&spec.sections),
         footer: has_way_out(WayOut::Cancel)
            .then(|| close("Cancel"))
            .into_iter()
            .chain(own)
            .chain(has_way_out(WayOut::Close).then(|| close("Close")))
            .collect(),
      }
   }

   fn choice<'a>(&self, spec: &'a PageDialogSpec) -> Dialog<'a> {
      let is_text = |section: &DialogSection| matches!(section, DialogSection::Text { .. });
      let is_buttons = |section: &&DialogSection| matches!(section, DialogSection::Buttons { .. });
      if !spec.sections.iter().any(is_text) {
         return Dialog {
            title:    &spec.title,
            subtitle: None,
            size:     Size::Small,
            body:     self.body(&spec.sections),
            footer:   Vec::new(),
         };
      }
      let mut footer = Vec::new();
      for section in &spec.sections {
         if let DialogSection::Buttons { buttons, .. } = section {
            for (at, button) in buttons.iter().enumerate().rev() {
               let mut button = button.clone();
               button.primary = at == 0;
               let id = format!("velacord-choice-{at}");
               footer.push(self.button(&id, &button, ButtonHeight::Medium));
            }
         }
      }
      let others = spec.sections.iter().filter(|section| !is_buttons(section));
      Dialog {
         title: &spec.title,
         subtitle: None,
         size: Size::Medium,
         body: self.body(others),
         footer,
      }
   }

   fn form<'a>(&self, form: &'a Form) -> Dialog<'a> {
      let colors = &self.ui.colors;
      let missing = || {
         let text = "This Discord build doesn't show its text field to Velacord.";
         self.words(text, Some(colors.bad), 13.5)
      };
      let status = match &form.status {
         Status::Idle => None,
         Status::Working(text) => self.words(text, Some(colors.good), 13.0),
         Status::Failed(text) => self.words(text, Some(colors.bad), 13.0),
      };
      let cancel = self.footer_button(
         "velacord-url-cancel",
         "Cancel",
         ButtonKind::Secondary,
         Action::close(),
      );
      let submit = (!matches!(form.status, Status::Working(_))).then(|| {
         let action = Action::Here(form::submit);
         self.footer_button(
            "velacord-url-install",
            form.button,
            ButtonKind::Primary,
            action,
         )
      });
      let field = self.form_field(form).or_else(missing);
      let body = self.ui.stack(10.0).styled(full);
      Dialog {
         title:    &form.title,
         subtitle: form.subtitle.as_deref(),
         size:     Size::Medium,
         body:     body.with_all(field).with_all(status),
         footer:   iter::once(cancel).chain(submit).collect(),
      }
   }

   fn form_field(&self, form: &Form) -> Option<BareBox> {
      let entity = unsafe { FORM.entity(self.app, self.window, form.hint) }?;
      if form.is_new {
         unsafe { entity.write(self.app, self.window, "") };
      }
      let field = entity.element(Shape::line(form.hint))?;
      self.ui.stack(4.0).styled(full).holding(field)
   }

   fn card(&self, window: RawElement, progress: f32) -> Option<BareBox> {
      let id = format!("velacord-window-{}", self.number);
      let card = self.windows.identified(self.div(), &id).styled(|s| {
         s.set(s.at.display, FLEX_DISPLAY);
         if progress < 1.0 && !scales() {
            s.float(s.at.opacity, progress.max(0.0));
         }
      });
      card.holding(scaled(window, progress, self.number))
   }

   fn scrim(&self, is_side: bool, progress: f32) -> BareBox {
      let alpha = progress.clamp(0.0, 1.0);
      self.div().styled(|s| {
         covering(s);
         s.set(s.at.display, FLEX_DISPLAY);
         if is_side {
            s.set(s.at.flex.align, STRETCHED_ITEMS);
            s.set(s.at.flex.justify, END_PACKED);
            s.pad(12.0);
            s.plain_ground(black(0.18 * alpha));
         } else {
            s.set(s.at.flex.align, CENTERED_ITEMS);
            s.set(s.at.flex.justify, CENTERED_ITEMS);
            s.plain_ground(black(0.68 * alpha));
         }
      })
   }
}

pub fn draw(window: *mut c_void, app: *mut c_void) -> Option<BareBox> {
   static SCRIM: ClosureTable = listener::<Scrim>();
   static CARD: ClosureTable = listener::<Card>();
   let (windows, kit) = WINDOWS.get().zip(toolkit())?;
   let Frame {
      content,
      progress,
      is_moving,
      is_open,
      number,
   } = stage::frame()?;
   if is_moving {
      draw_next_frame(window, app);
   }
   actions::forget_all();
   let canvas = Canvas {
      ui: Ui::new(kit),
      windows,
      window,
      app,
      number,
   };
   let dialog = match &content {
      Content::Page(page) => canvas.page(&page.spec),
      Content::Choice(spec, _) => canvas.choice(spec),
      Content::Form(form) => canvas.form(form),
   };
   let mut scrim = canvas.scrim(dialog.size == Size::Side, progress);
   let runs_on_close = Handler::new(kit, &raw const CLOSED, 0);
   let mut card = canvas.card(windows.build(dialog, runs_on_close), progress)?;
   if !is_open {
      return Some(scrim.with(card));
   }
   block_mouse(&mut scrim);
   listen(&mut scrim, &SCRIM);
   listen(&mut card, &CARD);
   Some(scrim.with(card).with_all(canvas.row_menu()))
}

#[cfg(test)]
mod tests {
   use std::sync::Arc;

   use super::*;
   use crate::modal::DialogButton;

   fn spec(size: Option<DialogSize>, footer: &[bool]) -> PageDialogSpec {
      let dialog = size.map(|size| {
         DialogSection::Dialog {
            size,
            subtitle: None,
         }
      });
      let buttons = footer.iter().map(|&primary| {
         DialogButton {
            label: "Go".to_owned(),
            primary,
            danger: false,
            on_press: Arc::new(|| ()),
         }
      });
      PageDialogSpec {
         title:    "Title".to_owned(),
         sections: dialog
            .into_iter()
            .chain([DialogSection::Footer(buttons.collect())])
            .collect(),
      }
   }

   #[test]
   fn every_window_without_its_own_way_out_gets_one() {
      let way = |size, footer: &[bool]| way_out(&spec(size, footer));
      assert_eq!(way(None, &[]), Some(WayOut::Close));
      assert_eq!(way(None, &[false]), Some(WayOut::Close));
      assert_eq!(way(None, &[false, true]), Some(WayOut::Cancel));
      for size in [DialogSize::Small, DialogSize::Medium, DialogSize::Large] {
         assert_eq!(way(Some(size), &[]), Some(WayOut::Close));
         assert_eq!(way(Some(size), &[false]), None);
         assert_eq!(way(Some(size), &[true]), None);
      }
      assert_eq!(way(Some(DialogSize::Side), &[]), None);
   }
}
