use std::{
   sync::{
      Arc,
      Condvar,
      Mutex,
      PoisonError,
   },
   time::Duration,
};

use super::{
   overlay,
   spec::{
      ModalButton,
      ModalSection,
      PageModalSpec,
   },
   stage::{
      self,
      Content,
   },
};
use crate::switches::locked;

const NOTHING: i32 = -1;

pub struct ChoiceOption {
   pub danger: bool,
   pub label:  String,
}

#[derive(Default)]
pub struct Choice {
   answer: Mutex<Option<i32>>,
   given:  Condvar,
}

impl Choice {
   fn pick(&self, answer: i32) {
      locked(&self.answer).get_or_insert(answer);
      self.given.notify_all();
   }

   pub(super) fn close(&self) {
      self.pick(NOTHING);
   }

   pub fn wait(&self, longest: Duration) -> Option<i32> {
      let is_open = |answer: &mut Option<i32>| answer.is_none();
      let waited = self
         .given
         .wait_timeout_while(locked(&self.answer), longest, is_open);
      *waited.unwrap_or_else(PoisonError::into_inner).0
   }
}

fn button(choice: &Arc<Choice>, option: ChoiceOption, at: i32) -> ModalButton {
   let choice = Arc::clone(choice);
   ModalButton {
      label:    option.label,
      primary:  false,
      danger:   option.danger,
      on_press: Arc::new(move || finish(&choice, at)),
   }
}

pub fn open_choice(
   title: String,
   body: Option<ModalSection>,
   options: Vec<ChoiceOption>,
) -> Arc<Choice> {
   let choice = Arc::new(Choice::default());
   if !overlay::hooked() {
      choice.close();
      return choice;
   }
   let buttons: Vec<ModalButton> = options
      .into_iter()
      .zip(0..)
      .map(|(option, at)| button(&choice, option, at))
      .collect();
   let buttons = (!buttons.is_empty()).then_some(ModalSection::Buttons {
      buttons,
      title: None,
   });
   let spec = PageModalSpec {
      title,
      sections: body.into_iter().chain(buttons).collect(),
   };
   stage::show_over_page(Content::Choice(spec, Arc::clone(&choice)));
   choice
}

pub fn ask(
   title: String,
   body: Option<ModalSection>,
   options: Vec<ChoiceOption>,
   longest: Duration,
) -> i32 {
   let choice = open_choice(title, body, options);
   choice.wait(longest).unwrap_or_else(|| {
      dismiss_choice(&choice);
      NOTHING
   })
}

pub fn dismiss_choice(choice: &Arc<Choice>) {
   finish(choice, NOTHING);
}

fn finish(choice: &Arc<Choice>, answer: i32) {
   choice.pick(answer);
   stage::close_if(
      |content| matches!(content, Content::Choice(_, open) if Arc::ptr_eq(open, choice)),
   );
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_first_answer_counts() {
      let choice = Choice::default();
      assert_eq!(choice.wait(Duration::ZERO), None);
      choice.pick(2);
      choice.close();
      assert_eq!(choice.wait(Duration::ZERO), Some(2));
   }

   #[test]
   fn without_windows_a_choice_is_closed_at_once() {
      let choice = open_choice("Which?".to_owned(), None, Vec::new());
      assert_eq!(choice.wait(Duration::ZERO), Some(NOTHING));
   }
}
