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
   parts::{
      Canvas,
      full,
      plate,
   },
   spec::{
      DialogSection,
      OnTurn,
      WhenPressed,
   },
   tree::Tree,
   typed_values::FieldSpec,
};
use crate::{
   gpui::{
      BareBox,
      ButtonHeight,
      ButtonKind,
      RawElement,
      Style,
      append_any,
      chrome::faded,
      discords_select,
   },
   switches::Flag,
};

pub struct Select<'a> {
   pub id:      &'a str,
   pub shown:   &'a str,
   pub open:    bool,
   pub checks:  bool,
   pub toggle:  &'a WhenPressed,
   pub options: &'a [(String, bool, WhenPressed)],
}

impl Canvas {
   pub fn body<'a>(&self, sections: impl IntoIterator<Item = &'a DialogSection>) -> BareBox {
      let sections = sections.into_iter().enumerate();
      self
         .ui
         .stack(14.0)
         .styled(full)
         .with_all(sections.filter_map(|(at, section)| self.section(at, section)))
   }

   fn section(&self, at: usize, section: &DialogSection) -> Option<BareBox> {
      Some(match section {
         DialogSection::Footer(_) | DialogSection::Dialog { .. } => return None,
         DialogSection::Badges(badges) => return self.badges(badges),
         DialogSection::Tree {
            root,
            page,
            on_event,
         } => return Tree::new(self, *page, on_event).draw(root),
         DialogSection::Buttons { buttons, title } => {
            let id = format!("velacord-modal-btn-{at}");
            let row = self.small_buttons(self.ui.wrapping_row(8.0), &id, buttons);
            self.titled(8.0, None, title.as_deref()).with(row)
         },
         DialogSection::Text { text, title } => {
            let block = self.titled(6.0, None, title.as_deref());
            block.with_all(self.paragraphs(text))
         },
         DialogSection::Notice {
            danger,
            title,
            text,
         } => self.notice(*danger, title, text),
         DialogSection::Code {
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
         DialogSection::Rows {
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
         DialogSection::Switch { .. }
         | DialogSection::Select { .. }
         | DialogSection::Field { .. }
         | DialogSection::AddField { .. } => return self.control(section),
      })
   }

   fn control(&self, section: &DialogSection) -> Option<BareBox> {
      Some(match section {
         DialogSection::Switch {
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
         DialogSection::Select {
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
         DialogSection::Field {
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
               filled: 0,
               shape: Shape {
                  multiline: *multiline,
                  ..Shape::line("")
               },
               on_change,
            });
            let block = self.titled(6.0, Some(label), description.as_deref());
            block.with_all(field)
         },
         DialogSection::AddField {
            id,
            placeholder,
            add,
            on_change,
         } => {
            let field = self.field(&FieldSpec {
               id,
               initial: "",
               filled: 0,
               shape: Shape::line(placeholder),
               on_change,
            });
            let look = (ButtonKind::Primary, ButtonHeight::Small);
            let called_on_click = self.handler(&CLICKED, Action::Press(add.on_press.clone()));
            let id = format!("{id}-add");
            let add = self.ui.kit.button(&id, &add.label, look, called_on_click);
            self
               .ui
               .row(8.0)
               .with_all(field.map(|field| field.styled(Style::shrinks_to_nothing)))
               .with_button(add)
         },
         _ => return None,
      })
   }

   fn notice(&self, danger: bool, title: &str, text: &str) -> BareBox {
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
   ) -> BareBox {
      let on_change = self.handler(&TURNED, Action::Turn(run));
      self.ui.kit.switch(id, label, about, on, on_change)
   }

   pub fn field(&self, field: &FieldSpec<'_>) -> Option<BareBox> {
      self.wide(unsafe { field.draw(self.window, self.app) }?)
   }

   fn discords_select(&self, select: &Select<'_>) -> Option<RawElement> {
      if select.checks || !self.ui.kit.holds_elements() {
         return None;
      }
      let names: Vec<&str> = select.options.iter().map(|(name, ..)| &**name).collect();
      let chosen = select.options.iter().position(|(_, chosen, _)| *chosen);
      let runs = select.options.iter().map(|(.., run)| run.clone()).collect();
      let number = Action::Choose(runs).keep();
      discords_select(select.id, &names, chosen, &raw const CHOSEN, number)
   }

   pub fn select(&self, mut block: BareBox, select: &Select<'_>) -> BareBox {
      static IS_DEAF: Flag = Flag::off();
      if let Some(mut native) = self.discords_select(select)
         && append_any(&mut block, &mut native)
      {
         return block;
      }
      let options: Vec<(&str, bool)> = select
         .options
         .iter()
         .map(|(name, chosen, _)| (&**name, *chosen))
         .collect();
      let clickable = |mut div: BareBox, at: Option<usize>| {
         let run = at.map_or(select.toggle, |at| &select.options[at].2);
         if !pressable(&mut div, run.clone()) && IS_DEAF.turn(true) {
            log::warn!("windows: mouse presses don't arrive, selects can't be opened");
         }
         div
      };
      let (picker, menu) = self.ui.dropdown(
         (select.shown, select.open, select.checks),
         &options,
         clickable,
      );
      block.with(picker).with_all(menu)
   }
}
