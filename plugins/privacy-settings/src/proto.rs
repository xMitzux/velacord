pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
   let mut out = Vec::with_capacity(text.len() * 3 / 4);
   let mut buffer = 0u32;
   let mut bits = 0;
   for byte in text.bytes() {
      if byte == b'=' {
         break;
      }
      let value = match byte {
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

pub enum Field<'a> {
   Number(u64),
   Fixed(u64),
   Bytes(&'a [u8]),
}

pub fn fields(bytes: &[u8]) -> Option<Vec<(u64, Field<'_>)>> {
   let mut found = Vec::new();
   let mut at = 0;
   while at < bytes.len() {
      let key = varint(bytes, &mut at)?;
      let (number, wire) = (key >> 3, key & 7);
      match wire {
         0 => found.push((number, Field::Number(varint(bytes, &mut at)?))),
         1 => {
            let raw = bytes.get(at..at + 8)?;
            found.push((
               number,
               Field::Fixed(u64::from_le_bytes(raw.try_into().ok()?)),
            ));
            at += 8;
         },
         2 => {
            let length = usize::try_from(varint(bytes, &mut at)?).ok()?;
            let end = at.checked_add(length)?;
            found.push((number, Field::Bytes(bytes.get(at..end)?)));
            at = end;
         },
         5 => at += 4,
         _ => return None,
      }
   }
   Some(found)
}

pub fn message(bytes: &[u8], wanted: u64) -> Option<&[u8]> {
   fields(bytes)?
      .into_iter()
      .rev()
      .find_map(|(number, field)| {
         match field {
            Field::Bytes(body) if number == wanted => Some(body),
            _ => None,
         }
      })
}

pub fn number(bytes: &[u8], wanted: u64) -> Option<u64> {
   fields(bytes)?
      .into_iter()
      .rev()
      .find_map(|(number, field)| {
         match field {
            Field::Number(value) if number == wanted => Some(value),
            _ => None,
         }
      })
}

pub fn wrapped_number(bytes: &[u8], wanted: u64) -> Option<u64> {
   let inner = message(bytes, wanted)?;
   Some(number(inner, 1).unwrap_or(0))
}

pub fn wrapped_bool(bytes: &[u8], wanted: u64) -> Option<bool> {
   wrapped_number(bytes, wanted).map(|value| value != 0)
}

pub fn wrapped_text(bytes: &[u8], wanted: u64) -> Option<String> {
   let inner = message(bytes, wanted)?;
   Some(
      message(inner, 1)
         .map(|text| String::from_utf8_lossy(text).into_owned())
         .unwrap_or_default(),
   )
}

pub fn id_list(bytes: &[u8], wanted: u64) -> Vec<u64> {
   let Some(all) = fields(bytes) else {
      return Vec::new();
   };
   let mut ids = Vec::new();
   for (number, field) in all {
      if number != wanted {
         continue;
      }
      match field {
         Field::Fixed(value) => ids.push(value),
         Field::Bytes(packed) if packed.len() % 8 == 0 => {
            for chunk in packed.chunks_exact(8) {
               if let Ok(raw) = chunk.try_into() {
                  ids.push(u64::from_le_bytes(raw));
               }
            }
         },
         Field::Number(value) => ids.push(value),
         Field::Bytes(_) => {},
      }
   }
   ids
}
