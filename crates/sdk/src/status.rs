pub const TRIES: u32 = 4;

const STATUS_BLOCK: u64 = 11;
const STATUS: u64 = 1;
const CUSTOM: u64 = 2;
const ENDS_AT: u64 = 4;
const SET_AT: u64 = 5;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire<'a> {
   Number(u64),
   Bytes(&'a [u8]),
}

#[derive(Clone, Copy, Debug)]
pub struct Field<'a> {
   pub number: u64,
   pub wire:   Wire<'a>,
   whole:      &'a [u8],
}

#[must_use]
pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
   let mut out = Vec::with_capacity(text.len() * 3 / 4);
   let mut buffer = 0u32;
   let mut bits = 0;
   for byte in text.bytes() {
      let value = match byte {
         b'=' => break,
         b'A'..=b'Z' => byte - b'A',
         b'a'..=b'z' => byte - b'a' + 26,
         b'0'..=b'9' => byte - b'0' + 52,
         b'+' | b'-' => 62,
         b'/' | b'_' => 63,
         b'\n' | b'\r' | b' ' => continue,
         _ => return None,
      };
      buffer = (buffer << 6) | u32::from(value);
      bits += 6;
      if bits >= 8 {
         bits -= 8;
         out.push(u8::try_from((buffer >> bits) & 0xFF).ok()?);
      }
   }
   Some(out)
}

#[must_use]
pub fn encode_base64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let joined = chunk.iter().enumerate().fold(0u32, |acc, (at, byte)| {
         acc | (u32::from(*byte) << (16 - 8 * at))
      });
      for at in 0..4 {
         if at <= chunk.len() {
            let index = (joined >> (18 - 6 * at)) & 0x3F;
            out.push(char::from(ALPHABET[index as usize]));
         } else {
            out.push('=');
         }
      }
   }
   out
}

fn varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
   let mut value = 0u64;
   for shift in (0..64).step_by(7) {
      let byte = *bytes.get(*at)?;
      *at += 1;
      value |= u64::from(byte & 0x7F) << shift;
      if byte & 0x80 == 0 {
         return Some(value);
      }
   }
   None
}

#[must_use]
pub fn fields(bytes: &[u8]) -> Option<Vec<Field<'_>>> {
   let mut at = 0;
   let mut found = Vec::new();
   while at < bytes.len() {
      let start = at;
      let key = varint(bytes, &mut at)?;
      let fixed = |at: &mut usize, size: usize| {
         let raw = bytes.get(*at..at.checked_add(size)?)?;
         *at += size;
         let mut whole = [0; 8];
         whole[..size].copy_from_slice(raw);
         Some(Wire::Number(u64::from_le_bytes(whole)))
      };
      let wire = match key & 7 {
         0 => Wire::Number(varint(bytes, &mut at)?),
         1 => fixed(&mut at, 8)?,
         2 => {
            let length = usize::try_from(varint(bytes, &mut at)?).ok()?;
            let end = at.checked_add(length)?;
            let body = bytes.get(at..end)?;
            at = end;
            Wire::Bytes(body)
         },
         5 => fixed(&mut at, 4)?,
         _ => return None,
      };
      found.push(Field {
         number: key >> 3,
         wire,
         whole: &bytes[start..at],
      });
   }
   Some(found)
}

#[must_use]
pub fn bytes_of<'a>(list: &[Field<'a>], wanted: u64) -> Option<&'a [u8]> {
   list.iter().rev().find_map(|field| {
      match field.wire {
         Wire::Bytes(body) if field.number == wanted => Some(body),
         _ => None,
      }
   })
}

#[must_use]
pub fn number_of(list: &[Field<'_>], wanted: u64) -> Option<u64> {
   list.iter().rev().find_map(|field| {
      match field.wire {
         Wire::Number(value) if field.number == wanted => Some(value),
         _ => None,
      }
   })
}

fn push_varint(out: &mut Vec<u8>, mut value: u64) {
   loop {
      let byte = u8::try_from(value & 0x7F).unwrap_or(0);
      value >>= 7;
      if value == 0 {
         out.push(byte);
         return;
      }
      out.push(byte | 0x80);
   }
}

pub fn push_bytes(out: &mut Vec<u8>, number: u64, body: &[u8]) {
   push_varint(out, (number << 3) | 2);
   push_varint(out, body.len() as u64);
   out.extend_from_slice(body);
}

pub fn push_fixed64(out: &mut Vec<u8>, number: u64, value: u64) {
   push_varint(out, (number << 3) | 1);
   out.extend_from_slice(&value.to_le_bytes());
}

fn block(settings: &str) -> Option<Vec<u8>> {
   let bytes = decode_base64(settings)?;
   Some(
      bytes_of(&fields(&bytes)?, STATUS_BLOCK)
         .unwrap_or_default()
         .to_vec(),
   )
}

#[must_use]
pub fn status_in(settings: &str) -> Option<Option<String>> {
   let block = block(settings)?;
   let Some(wrapper) = bytes_of(&fields(&block)?, STATUS) else {
      return Some(None);
   };
   Some(bytes_of(&fields(wrapper)?, 1).map(|text| String::from_utf8_lossy(text).into_owned()))
}

#[must_use]
pub fn custom_in(settings: &str) -> Option<Vec<u8>> {
   Some(
      bytes_of(&fields(&block(settings)?)?, CUSTOM)
         .unwrap_or_default()
         .to_vec(),
   )
}

#[must_use]
pub fn change(settings: &str, status: &str, custom: Option<&[u8]>, now: u64) -> Option<String> {
   let old = block(settings)?;
   let mut wrapper = Vec::new();
   push_bytes(&mut wrapper, 1, status.as_bytes());
   let mut new = Vec::new();
   push_bytes(&mut new, STATUS, &wrapper);
   if let Some(custom) = custom.filter(|custom| !custom.is_empty()) {
      push_bytes(&mut new, CUSTOM, custom);
   }
   for field in fields(&old)? {
      let replaced = matches!(field.number, STATUS | ENDS_AT | SET_AT)
         || (field.number == CUSTOM && custom.is_some());
      if !replaced {
         new.extend_from_slice(field.whole);
      }
   }
   let mut set_at = vec![1 << 3];
   push_varint(&mut set_at, now);
   push_bytes(&mut new, SET_AT, &set_at);
   let mut top = Vec::new();
   push_bytes(&mut top, STATUS_BLOCK, &new);
   Some(format!("{{\"settings\":\"{}\"}}", encode_base64(&top)))
}

#[must_use]
pub fn retry_after(answer: &str) -> u32 {
   let wait = answer
      .split_once("\"retry_after\"")
      .and_then(|(_, rest)| rest.trim_start().strip_prefix(':'))
      .and_then(|rest| {
         let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
         let rest = rest.trim_start();
         let (whole, rest) = rest.split_at(digits(rest));
         let part = rest.strip_prefix('.').unwrap_or_default();
         let part = &part[..digits(part).min(3)];
         let seconds = whole.parse::<u32>().ok()?;
         Some(seconds.min(60) * 1000 + format!("{part:0<3}").parse::<u32>().ok()?)
      })
      .unwrap_or(5000);
   wait.clamp(500, 60_000) + 250
}

#[cfg(test)]
mod tests {
   use super::*;

   const NOW: u64 = 1_797_963_018_858;

   fn settings(status: &str) -> String {
      let mut wrapper = Vec::new();
      push_bytes(&mut wrapper, 1, status.as_bytes());
      let mut custom = Vec::new();
      push_bytes(&mut custom, 1, "gone fishing".as_bytes());
      let mut block = Vec::new();
      push_bytes(&mut block, STATUS, &wrapper);
      push_bytes(&mut block, CUSTOM, &custom);
      push_bytes(&mut block, 3, &[]);
      push_fixed64(&mut block, ENDS_AT, 1234);
      push_bytes(&mut block, SET_AT, &[8, 1]);
      push_bytes(&mut block, 9, b"later");
      let mut top = Vec::new();
      push_bytes(&mut top, 1, b"unrelated");
      push_bytes(&mut top, STATUS_BLOCK, &block);
      encode_base64(&top)
   }

   fn sent(body: &str) -> String {
      body
         .trim_start_matches("{\"settings\":\"")
         .trim_end_matches("\"}")
         .to_owned()
   }

   fn numbers(settings: &str) -> Vec<u64> {
      let mut found = fields(&block(settings).unwrap())
         .unwrap()
         .iter()
         .map(|field| field.number)
         .collect::<Vec<_>>();
      found.sort_unstable();
      found
   }

   #[test]
   fn a_new_status_keeps_the_text_and_the_activity_choice() {
      let old = settings("online");
      let new = sent(&change(&old, "dnd", None, NOW).unwrap());
      assert_eq!(status_in(&new), Some(Some("dnd".to_owned())));
      assert_eq!(custom_in(&new), custom_in(&old));
      assert_eq!(numbers(&new), [1, 2, 3, 5, 9]);
   }

   #[test]
   fn the_time_of_the_change_is_sent_along() {
      let new = sent(&change(&settings("online"), "dnd", None, NOW).unwrap());
      let block = block(&new).unwrap();
      let set_at = bytes_of(&fields(&block).unwrap(), SET_AT).unwrap().to_vec();
      assert_eq!(number_of(&fields(&set_at).unwrap(), 1), Some(NOW));
   }

   #[test]
   fn a_preset_replaces_or_clears_the_text_only() {
      let old = settings("idle");
      let mut custom = Vec::new();
      push_bytes(&mut custom, 1, b"busy");
      let new = sent(&change(&old, "dnd", Some(&custom), NOW).unwrap());
      assert_eq!(custom_in(&new), Some(custom));
      assert_eq!(numbers(&new), [1, 2, 3, 5, 9]);
      let cleared = sent(&change(&old, "dnd", Some(&[]), NOW).unwrap());
      assert_eq!(numbers(&cleared), [1, 3, 5, 9]);
   }

   #[test]
   fn settings_without_a_status_work_and_broken_ones_are_refused() {
      let new = sent(&change("", "idle", None, NOW).unwrap());
      assert_eq!(status_in(&new), Some(Some("idle".to_owned())));
      assert_eq!(status_in(""), Some(None));
      assert_eq!(change("!", "idle", None, NOW), None);
      assert_eq!(change("Wv//", "idle", None, NOW), None);
   }

   #[test]
   fn the_wait_comes_from_the_answer() {
      assert_eq!(
         retry_after(r#"{"message": "slow down", "retry_after": 1.682, "global": false}"#),
         1932
      );
      assert_eq!(retry_after(r#"{"retry_after":11}"#), 11_250);
      assert_eq!(retry_after(r#"{"retry_after":900}"#), 60_250);
      assert_eq!(retry_after("nothing here"), 5250);
   }

   #[test]
   fn base64_goes_both_ways() {
      for text in ["", "a", "ab", "abc", "abcd"] {
         assert_eq!(
            decode_base64(&encode_base64(text.as_bytes())).as_deref(),
            Some(text.as_bytes())
         );
      }
   }
}
