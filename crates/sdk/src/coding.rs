use std::iter;

const SIXES: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const HEX: &[u8; 16] = b"0123456789ABCDEF";
const NONE: u8 = u8::MAX;
const VALUES: [u8; 256] = {
   let mut values = [NONE; 256];
   let mut at = 0;
   while at < SIXES.len() {
      values[SIXES[at] as usize] = at as u8;
      at += 1;
   }
   values[b'-' as usize] = 62;
   values[b'_' as usize] = 63;
   values
};

#[must_use]
pub fn percent(text: &str) -> String {
   let mut out = String::with_capacity(text.len() + text.len() / 2);
   for byte in text.bytes() {
      match byte {
         b'-' | b'.' | b'_' | b'~' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => {
            out.push(char::from(byte));
         },
         _ => {
            let digits = [byte >> 4, byte & 15].map(|digit| char::from(HEX[usize::from(digit)]));
            out.push('%');
            out.extend(digits);
         },
      }
   }
   out
}

#[must_use]
pub fn from_percent(text: &str) -> String {
   let mut pieces = text.split('%');
   let mut out = Vec::with_capacity(text.len());
   out.extend_from_slice(pieces.next().unwrap_or_default().as_bytes());
   for piece in pieces {
      let sign = piece
         .get(..2)
         .filter(|digits| !digits.starts_with('+'))
         .and_then(|digits| u8::from_str_radix(digits, 16).ok());
      out.push(sign.unwrap_or(b'%'));
      out.extend_from_slice(&piece.as_bytes()[if sign.is_some() { 2 } else { 0 }..]);
   }
   String::from_utf8_lossy(&out).into_owned()
}

#[must_use]
pub fn form_bytes(text: &str) -> Option<Vec<u8>> {
   let mut letters = text.bytes();
   let mut out = Vec::with_capacity(text.len());
   while let Some(letter) = letters.next() {
      out.push(match letter {
         b'+' => b' ',
         b'%' => {
            let mut half = || char::from(letters.next()?).to_digit(16);
            (half()? * 16 + half()?) as u8
         },
         plain => plain,
      });
   }
   Some(out)
}

#[must_use]
pub fn little(bytes: &[u8], at: usize, width: usize) -> Option<u64> {
   let number = bytes.get(at..at.checked_add(width)?)?;
   let highest_first = number.iter().rev();
   Some(highest_first.fold(0, |sum, byte| (sum << 8) | u64::from(*byte)))
}

#[must_use]
pub fn six_bits(letter: u8) -> Option<u8> {
   Some(VALUES[usize::from(letter)]).filter(|value| *value != NONE)
}

#[must_use]
pub fn base64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   let mut held = 0u32;
   let mut bits = 0;
   for byte in bytes {
      held = held << 8 | u32::from(*byte);
      bits += 8;
      while bits >= 6 {
         bits -= 6;
         out.push(char::from(SIXES[(held >> bits) as usize & 63]));
      }
   }
   if bits > 0 {
      out.push(char::from(SIXES[(held << (6 - bits)) as usize & 63]));
   }
   let missing = out.len().next_multiple_of(4) - out.len();
   out.extend(iter::repeat_n('=', missing));
   out
}

#[must_use]
pub fn from_base64(text: &str) -> Option<Vec<u8>> {
   let mut out = Vec::with_capacity(text.len().div_ceil(4) * 3);
   let mut group = 0u32;
   let mut filled = 0;
   let letters = text.bytes().take_while(|letter| *letter != b'=');
   for letter in letters.filter(|letter| !letter.is_ascii_whitespace()) {
      group = group << 6 | u32::from(six_bits(letter)?);
      filled += 1;
      if filled == 4 {
         out.extend_from_slice(&group.to_be_bytes()[1..]);
         group = 0;
         filled = 0;
      }
   }
   match filled {
      0 => {},
      1 => return None,
      _ => {
         let bytes = (group << (24 - 6 * filled)).to_be_bytes();
         out.extend_from_slice(&bytes[1..filled]);
      },
   }
   Some(out)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_form_text_gives_its_bytes() {
      assert_eq!(
         form_bytes("a+b%21%C3%a4").as_deref(),
         Some("a b!ä".as_bytes())
      );
      assert_eq!(form_bytes("%4"), None);
      assert_eq!(form_bytes("100%zz"), None);
   }

   #[test]
   fn numbers_are_read_lowest_byte_first() {
      let bytes = [9, 0x34, 0x12, 0, 1];
      assert_eq!(little(&bytes, 1, 2), Some(0x1234));
      assert_eq!(little(&bytes, 1, 4), Some(0x0100_1234));
      assert_eq!(little(&bytes, 3, 4), None);
      assert_eq!(little(&bytes, usize::MAX, 2), None);
   }

   #[test]
   fn only_harmless_letters_stay_in_an_address() {
      assert_eq!(percent("Az09-._~"), "Az09-._~");
      assert_eq!(percent("a b/ü%"), "a%20b%2F%C3%BC%25");
      assert_eq!(from_percent("a%20b%2F%C3%BC%25"), "a b/ü%");
      for odd in ["", "%", "100%", "%4", "%zz", "%+1", "%ü", "a%%41"] {
         assert_eq!(from_percent(odd), odd.replace("%41", "A"), "{odd:?}");
      }
   }

   #[test]
   fn bytes_travel_as_letters() {
      for (bytes, letters) in [
         (&b""[..], ""),
         (b"V", "Vg=="),
         (b"Ve", "VmU="),
         (b"Vel", "VmVs"),
         (&[0xFB, 0xEF, 0xFF, 0], "++//AA=="),
      ] {
         assert_eq!(base64(bytes), letters);
         assert_eq!(from_base64(letters).as_deref(), Some(bytes));
         assert_eq!(
            from_base64(letters.trim_end_matches('=')).as_deref(),
            Some(bytes)
         );
      }
   }

   #[test]
   fn other_ways_to_write_the_letters_are_read_too() {
      assert_eq!(from_base64("--__"), from_base64("++//"));
      assert_eq!(from_base64("Vm\r\n Vs").as_deref(), Some(&b"Vel"[..]));
      for broken in ["V", "VmVsV", "Vm.s", "Vmü"] {
         assert_eq!(from_base64(broken), None, "{broken:?}");
      }
   }
}
