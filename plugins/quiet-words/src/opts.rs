use velacord_sdk::{
   options,
   options::{
      Control,
      OptionRow,
   },
};

pub fn lines(key: &str, title: &str, description: &str, default: &str) -> OptionRow {
   OptionRow::of(
      [key, title, description],
      Control::Lines(default.to_owned()),
   )
}

pub fn flag(key: &str, default: bool) -> bool {
   match options::read(key) {
      options::Value::Switch(on) => on,
      _ => default,
   }
}

pub fn words(key: &str, default: &str) -> String {
   match options::read(key) {
      options::Value::Text(text) => text,
      _ => default.to_owned(),
   }
}
