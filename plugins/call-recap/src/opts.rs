use velacord_sdk::options;

pub fn flag(key: &str, default: bool) -> bool {
   match options::read(key) {
      options::Value::Switch(on) => on,
      _ => default,
   }
}

pub fn count(key: &str, default: u64) -> u64 {
   match options::read(key) {
      options::Value::Text(text) => text.trim().parse().unwrap_or(default),
      options::Value::Number(number) if number.is_finite() && number >= 0.0 => number as u64,
      _ => default,
   }
}
