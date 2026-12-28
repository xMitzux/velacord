use super::{
   actions::{
      Action,
      CHOSEN,
      CLICKED,
      TURNED,
      pressable,
   },
   code::Code,
   fields::Shape,
   page_fields::FieldSpec,
   parts::{
      Canvas,
      full,
      plate,
   },
   spec::{
      ModalSection,
      OnPress,
      OnTurn,
   },
   tree::Tree,
};
use crate::{
   gpui::{
      BtnSize,
      BtnVariant,
      RawAnyElement,
      RawDiv,
      Style,
      chrome::faded,
      native_select,
      push_any,
   },
   switches::Flag,
};

pub struct Select<'a> {
   pub id:      &'a str,
   pub shown:   &'a str,
   pub open:    bool,
   pub checks:  bool,
   pub toggle:  &'a OnPress,
   pub options: &'a [(String, bool, OnPress)],
}

impl Canvas {
   pub fn body<'a>(&self, sections: impl IntoIterator<Item = &'a ModalSection>) -> RawDiv {
      let sections = sections.into_iter().enumerate();
      self
         .ui
         .stack(14.0)
         .styled(full)
         .with_all(sections.filter_map(|(at, section)| self.section(at, section)))
   }

   fn section(&self, at: usize, section: &ModalSection) -> Option<RawDiv> {
      Some(match section {
         ModalSection::Footer(_) | ModalSection::Dialog { .. } => return None,
         ModalSection::Badges(badges) => return self.badges(badges),
         ModalSection::Tree {
            root,
            page,
            on_event,
         } => return Tree::new(self, *page, on_event).draw(root),
         ModalSection::Buttons { buttons, title } => {
            let id = format!("velacord-modal-btn-{at}");
            let row = self.small_buttons(self.ui.wrapping_row(8.0), &id, buttons);
            self.titled(8.0, None, title.as_deref()).with(row)
         },
         ModalSection::Text { text, title } => {
            let block = self.titled(6.0, None, title.as_deref());
            block.with_all(self.paragraphs(text))
         },
         ModalSection::Notice {
            danger,
            title,
            text,
         } => self.notice(*danger, title, text),
         ModalSection::Code {
            text,
            title,
            highlight,
            monospace,
         } => {
            let code = Code {
               id: &format!("velacord-code-{at}"),
               text,
               monospace: *monospace,
               highlight: *highlight,
            };
            let block = self.titled(6.0, None, title.as_deref());
            self.code(block, &code, self.number, at as u64)
         },
         ModalSection::Rows {
            rows,
            empty,
            title,
            description,
         } => {
            let block = self.titled(8.0, title.as_deref(), description.as_deref());
            let empty = empty.as_deref().filter(|_| rows.is_empty());
            let muted = Some(self.ui.colors.muted);
            let rows = rows.iter().enumerate();
            block
               .with_all(empty.and_then(|empty| self.words(empty, muted, 13.0)))
               .with_all(
                  rows.map(|(row_at, row)| self.row(row, &format!("velacord-row-{at}-{row_at}"))),
               )
         },
         ModalSection::Switch { .. }
         | ModalSection::Select { .. }
         | ModalSection::Field { .. }
         | ModalSection::AddField { .. } => return self.control(section),
      })
   }

   fn control(&self, section: &ModalSection) -> Option<RawDiv> {
      Some(match section {
         ModalSection::Switch {
            id,
            checked,
            label,
            description,
            on_toggle,
         } => {
            self.switch(
               id,
               label,
               description.as_deref(),
               *checked,
               on_toggle.clone(),
            )
         },
         ModalSection::Select {
            id,
            open,
            checks,
            chosen,
            label,
            description,
            options,
            toggle,
         } => {
            let block = self.titled(6.0, Some(label), description.as_deref());
            self.select(block, &Select {
               id,
               shown: chosen,
               open: *open,
               checks: *checks,
               toggle,
               options,
            })
         },
         ModalSection::Field {
            id,
            initial,
            multiline,
            label,
            description,
            on_change,
         } => {
            let field = self.field(&FieldSpec {
               id,
               initial,
               shape: Shape {
                  multiline: *multiline,
                  ..Shape::line("")
               },
               on_change,
            });
            let block = self.titled(6.0, Some(label), description.as_deref());
            block.with_all(field)
         },
         ModalSection::AddField {
            id,
            placeholder,
            add,
            on_change,
         } => {
            let field = self.field(&FieldSpec {
               id,
               initial: "",
               shape: Shape::line(placeholder),
               on_change,
            });
            let look = (BtnVariant::Primary, BtnSize::Small);
            let on_click = self.handler(&CLICKED, Action::Press(add.on_press.clone()));
            let id = format!("{id}-add");
            let add = self.ui.kit.button(&id, &add.label, look, on_click);
            self
               .ui
               .row(8.0)
               .with_all(field.map(|field| field.styled(Style::shrinks_to_nothing)))
               .with_button(add)
         },
         _ => return None,
      })
   }

   fn notice(&self, danger: bool, title: &str, text: &str) -> RawDiv {
      let colors = &self.ui.colors;
      let (line, fill) = if danger {
         (faded(colors.bad, 0.42), faded(colors.bad, 0.10))
      } else {
         (faded(colors.line, 0.24), faded(colors.text, 0.03))
      };
      let title = (!title.is_empty())
         .then(|| self.words(title, danger.then_some(colors.bad), 14.0))
         .flatten();
      let block = self.ui.stack(6.0).styled(|s| {
         plate(s, line, fill);
         s.pad(12.0);
      });
      block.with_all(title).with_all(self.paragraphs(text))
   }

   pub fn switch(
      &self,
      id: &str,
      label: &str,
      about: Option<&str>,
      on: bool,
      run: OnTurn,
   ) -> RawDiv {
      let on_change = self.handler(&TURNED, Action::Turn(run));
      self.ui.kit.switch(id, label, about, on, on_change)
   }

   pub fn field(&self, field: &FieldSpec<'_>) -> Option<RawDiv> {
      self.wide(unsafe { field.draw(self.window, self.app) }?)
   }

   fn native_select(&self, select: &Select<'_>) -> Option<RawAnyElement> {
      if select.checks || !self.ui.kit.holds_elements() {
         return None;
      }
      let names: Vec<&str> = select.options.iter().map(|(name, ..)| &**name).collect();
      let chosen = select.options.iter().position(|(_, chosen, _)| *chosen);
      let runs = select.options.iter().map(|(.., run)| run.clone()).collect();
      let number = Action::Choose(runs).keep();
      native_select(select.id, &names, chosen, &raw const CHOSEN, number)
   }

   pub fn select(&self, mut block: RawDiv, select: &Select<'_>) -> RawDiv {
      static IS_DEAF: Flag = Flag::off();
      if let Some(mut native) = self.native_select(select)
         && push_any(&mut block, &mut native)
      {
         return block;
      }
      let options: Vec<(&str, bool)> = select
         .options
         .iter()
         .map(|(name, chosen, _)| (&**name, *chosen))
         .collect();
      let clickable = |mut div: RawDiv, at: Option<usize>| {
         let run = at.map_or(select.toggle, |at| &select.options[at].2);
         if !pressable(&mut div, run.clone()) && IS_DEAF.turn(true) {
            log::warn!("desktop modal: no mouse-down listener, selects can't be pressed");
         }
         div
      };
      let (picker, menu) = self.ui.dropdown(
         select.shown,
         select.open,
         &options,
         select.checks,
         clickable,
      );
      block.with(picker).with_all(menu)
   }
}
