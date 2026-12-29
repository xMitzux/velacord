const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];

#[must_use]
pub fn count(amount: usize, one: &str, many: &str) -> String {
   let noun = if amount == 1 { one } else { many };
   format!("{amount} {noun}")
}

#[must_use]
pub fn clip(text: &str, most: usize) -> String {
   let words: Vec<&str> = text.split_whitespace().collect();
   let flat = words.join(" ");
   match flat.char_indices().nth(most) {
      Some((end, _)) => format!("{}…", flat[..end].trim_end()),
      None => flat,
   }
}

#[must_use]
pub fn size(bytes: u64) -> String {
   if bytes < 1024 {
      return format!("{bytes} B");
   }
   let mut amount = bytes as f64 / 1024.0;
   let mut units = UNITS.iter().peekable();
   while amount >= 1024.0 && units.len() > 1 {
      amount /= 1024.0;
      units.next();
   }
   let unit = units.peek().map_or("TB", |unit| **unit);
   let digits = usize::from(amount < 100.0);
   format!("{amount:.digits$} {unit}")
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn amounts_get_the_right_noun() {
      assert_eq!(count(1, "server", "servers"), "1 server");
      assert_eq!(count(0, "server", "servers"), "0 servers");
   }

   #[test]
   fn long_texts_are_cut_between_letters() {
      assert_eq!(clip("  ein\n kurzer  Satz ", 20), "ein kurzer Satz");
      assert_eq!(clip("ein kurzer Satz", 4), "ein…");
      assert_eq!(clip("äöü", 2), "äö…");
      assert_eq!(clip("äöü", 3), "äöü");
   }

   #[test]
   fn sizes_are_short() {
      assert_eq!(size(1023), "1023 B");
      assert_eq!(size(1536), "1.5 KB");
      assert_eq!(size(250 * 1024 * 1024), "250 MB");
      assert_eq!(size(u64::MAX), "16777216 TB");
   }
}
