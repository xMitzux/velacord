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
