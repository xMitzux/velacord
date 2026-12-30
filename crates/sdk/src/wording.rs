const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];

#[must_use]
pub fn count(amount: impl TryInto<u64>, one: &str, many: &str) -> String {
   let amount = amount.try_into().unwrap_or(u64::MAX);
   format!("{amount} {}", if amount == 1 { one } else { many })
}

#[must_use]
pub fn or_dash(amount: u64) -> String {
   if amount == 0 {
      "\u{2014}".to_owned()
   } else {
      amount.to_string()
   }
}

#[must_use]
pub fn filled(text: String) -> Option<String> {
   let inner = text.trim();
   if inner.len() == text.len() {
      return Some(text).filter(|text| !text.is_empty());
   }
   (!inner.is_empty()).then(|| inner.to_owned())
}

#[must_use]
pub fn ids<List: FromIterator<u64>>(text: &str) -> List {
   let words = text.split(|letter: char| letter == ',' || letter.is_whitespace());
   words.filter_map(|word| word.parse().ok()).collect()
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

#[must_use]
pub fn grouped(number: impl ToString, mark: &str) -> String {
   let digits = number.to_string();
   let mut groups = digits
      .as_bytes()
      .rchunks(3)
      .map(String::from_utf8_lossy)
      .collect::<Vec<_>>();
   groups.reverse();
   groups.join(mark)
}

#[must_use]
pub fn hex_color(text: &str) -> Option<u32> {
   let digits = text.trim().trim_start_matches('#');
   if digits.starts_with('+') {
      return None;
   }
   let number = u32::from_str_radix(digits, 16).ok()?;
   let doubled = |place: u32| ((number >> (4 * place)) & 0xF) * 0x11 << (8 * place);
   match digits.len() {
      6 => Some(number),
      3 => Some((0..3).map(doubled).sum()),
      _ => None,
   }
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
   fn a_blank_text_is_no_text() {
      for (text, inner) in [
         ("", None),
         (" \n", None),
         ("a b", Some("a b")),
         (" a ", Some("a")),
      ] {
         assert_eq!(filled(text.to_owned()).as_deref(), inner, "{text:?}");
      }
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

   #[test]
   fn long_numbers_are_split_in_threes() {
      assert_eq!(super::grouped(7, ","), "7");
      assert_eq!(super::grouped("123456", " "), "123 456");
      assert_eq!(super::grouped(9_876_543_210_u64, ","), "9,876,543,210");
   }

   #[test]
   fn colors_have_three_or_six_digits() {
      assert_eq!(super::hex_color(" #5865F2 "), Some(0x58_65F2));
      assert_eq!(super::hex_color("1af"), Some(0x11_AAFF));
      assert_eq!(super::hex_color("#12345"), None);
      assert_eq!(super::hex_color("+12"), None);
      assert_eq!(super::hex_color("gg0000"), None);
   }
}
