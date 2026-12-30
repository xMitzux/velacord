pub use crate::raw::velacord::api::options::{
   Choice,
   Control,
   IdKind,
   IdRow,
   Offer,
   OptionRow,
   Switch,
   Value,
   WhileOn,
   change,
   needs_restart,
   read,
   show,
   show_ids,
};
use crate::tweaks::Tweak;

pub trait Options: Sized {
   type Key;
   type Now;

   fn show() {}

   fn changed(key: String, value: Value) -> Option<(Self::Key, Self::Now)>;
}

impl Options for () {
   type Key = String;
   type Now = Value;

   fn changed(key: String, value: Value) -> Option<(String, Value)> {
      Some((key, value))
   }
}

impl From<[&str; 2]> for Offer {
   fn from(words: [&str; 2]) -> Self {
      let [value, label] = words.map(str::to_owned);
      Self { value, label }
   }
}

#[must_use]
pub fn one_of(usual: &str, offers: &[[&str; 2]]) -> Control {
   Control::Choice(Choice {
      usual:  usual.to_owned(),
      offers: offers.iter().copied().map(Offer::from).collect(),
   })
}

#[must_use]
pub const fn switch(on: bool) -> Control {
   Control::Switch(Switch { on, holds: None })
}

impl OptionRow {
   #[must_use]
   pub fn of([key, title, about]: [&str; 3], control: Control) -> Self {
      Self {
         key: key.to_owned(),
         title: title.to_owned(),
         about: (!about.is_empty()).then(|| about.to_owned()),
         control,
      }
   }

   #[must_use]
   pub fn button(texts: [&str; 3]) -> Self {
      Self::of(texts, Control::Button(None))
   }

   #[must_use]
   pub fn switch(texts: [&str; 3], on: bool) -> Self {
      Self::of(texts, switch(on))
   }

   #[must_use]
   pub fn line(texts: [&str; 3], usual: &str) -> Self {
      Self::of(texts, Control::Line(usual.to_owned()))
   }

   #[must_use]
   pub fn one_of(texts: [&str; 3], usual: &str, offers: &[[&str; 2]]) -> Self {
      Self::of(texts, one_of(usual, offers))
   }
}

#[derive(Default)]
pub struct List {
   rows: Vec<OptionRow>,
   ids:  Vec<IdRow>,
}

impl List {
   fn add(&mut self, texts: [&str; 3], control: Control) {
      self.rows.push(OptionRow::of(texts, control));
   }

   pub fn button(&mut self, texts: [&str; 3]) {
      self.add(texts, Control::Button(None));
   }

   pub fn switch(&mut self, texts: [&str; 3], on: bool) {
      self.add(texts, Control::Switch(Switch { on, holds: None }));
   }

   pub fn tweak(&mut self, texts: [&str; 3], on: bool, tweak: Tweak) {
      let holds = Some(WhileOn::Tweak(tweak.name().to_owned()));
      self.add(texts, Control::Switch(Switch { on, holds }));
   }

   pub fn hide(&mut self, texts: [&str; 3], on: bool, id: &str) {
      let holds = Some(WhileOn::Hide(id.to_owned()));
      self.add(texts, Control::Switch(Switch { on, holds }));
   }

   pub fn number(&mut self, texts: [&str; 3], usual: f64) {
      self.add(texts, Control::Number(usual));
   }

   pub fn line(&mut self, texts: [&str; 3], usual: &str) {
      self.add(texts, Control::Line(usual.to_owned()));
   }

   pub fn lines(&mut self, texts: [&str; 3], usual: &str) {
      self.add(texts, Control::Lines(usual.to_owned()));
   }

   pub fn secret(&mut self, texts: [&str; 3], usual: &str) {
      self.add(texts, Control::Secret(usual.to_owned()));
   }

   pub fn ids(&mut self, texts: [&str; 3], usual: &str, kind: IdKind) {
      self.line(texts, usual);
      let key = texts[0].to_owned();
      self.ids.push(IdRow { key, kind });
   }

   pub fn one_of(&mut self, texts: [&str; 3], usual: &str, offers: &[[&str; 2]]) {
      self.add(texts, one_of(usual, offers));
   }

   pub fn show(&self) {
      show(&self.rows);
   }

   pub fn show_with_ids(&self) {
      show(&self.rows);
      show_ids(&self.ids);
   }
}

#[must_use]
pub fn switched_on(key: &str, usual: bool) -> bool {
   match read(key) {
      Value::Switch(on) => on,
      _ => usual,
   }
}

#[must_use]
pub fn text(key: &str, usual: &str) -> String {
   match read(key) {
      Value::Text(text) => text,
      _ => usual.to_owned(),
   }
}

#[must_use]
pub fn number(key: &str, usual: f64) -> f64 {
   match read(key) {
      Value::Number(number) => number,
      _ => usual,
   }
}
