use crate::{
   app,
   coding,
   rest,
};

pub const MY_SETTINGS: &str = "/users/@me/settings-proto/1";

enum Value<'a> {
   Number(u64),
   Bytes(&'a [u8]),
}

struct Field<'a> {
   number: u64,
   value:  Value<'a>,
   whole:  &'a [u8],
}

#[derive(Default)]
pub struct Proto<'a>(Vec<Field<'a>>);

#[derive(Default)]
pub struct Draft(Vec<u8>);

impl Draft {
   fn digits(&mut self, mut number: u64) {
      while number > 0x7F {
         self.0.push(number as u8 | 0x80);
         number >>= 7;
      }
      self.0.push(number as u8);
   }

   #[must_use]
   pub fn number(mut self, field: u64, number: u64) -> Self {
      self.digits(field << 3);
      self.digits(number);
      self
   }

   #[must_use]
   pub fn fixed(mut self, field: u64, number: u64) -> Self {
      self.digits(field << 3 | 1);
      self.0.extend(number.to_le_bytes());
      self
   }

   #[must_use]
   pub fn bytes(mut self, field: u64, bytes: impl AsRef<[u8]>) -> Self {
      let bytes = bytes.as_ref();
      self.digits(field << 3 | 2);
      self.digits(bytes.len() as u64);
      self.0.extend(bytes);
      self
   }

   #[must_use]
   pub fn rest(mut self, proto: &Proto, stays: impl Fn(u64) -> bool) -> Self {
      for field in &proto.0 {
         if stays(field.number) {
            self.0.extend(field.whole);
         }
      }
      self
   }

   #[must_use]
   pub fn done(self) -> Vec<u8> {
      self.0
   }
}

impl AsRef<[u8]> for Draft {
   fn as_ref(&self) -> &[u8] {
      &self.0
   }
}

fn number(rest: &mut &[u8]) -> Option<u64> {
   let last = rest.iter().take(10).position(|byte| *byte < 0x80)?;
   let (digits, after) = rest.split_at(last + 1);
   *rest = after;
   let number = digits
      .iter()
      .rev()
      .fold(0, |number, byte| number << 7 | u64::from(byte & 0x7F));
   Some(number)
}

fn bytes<'a>(rest: &mut &'a [u8], length: u64) -> Option<&'a [u8]> {
   let (taken, after) = rest.split_at_checked(length.try_into().ok()?)?;
   *rest = after;
   Some(taken)
}

fn whole(eight: &[u8]) -> u64 {
   eight
      .iter()
      .rev()
      .fold(0, |number, byte| number << 8 | u64::from(*byte))
}

impl<'a> Proto<'a> {
   #[must_use]
   pub fn read(mut rest: &'a [u8]) -> Option<Self> {
      let mut fields = Vec::new();
      while !rest.is_empty() {
         let start = rest;
         let key = number(&mut rest)?;
         let value = match key & 7 {
            0 => Value::Number(number(&mut rest)?),
            1 => Value::Number(whole(bytes(&mut rest, 8)?)),
            2 => {
               let length = number(&mut rest)?;
               Value::Bytes(bytes(&mut rest, length)?)
            },
            5 => Value::Number(whole(bytes(&mut rest, 4)?)),
            _ => return None,
         };
         fields.push(Field {
            number: key >> 3,
            value,
            whole: &start[..start.len() - rest.len()],
         });
      }
      Some(Self(fields))
   }

   fn all(&self, number: u64) -> impl DoubleEndedIterator<Item = &Value<'a>> {
      let same = self.0.iter().filter(move |field| field.number == number);
      same.map(|field| &field.value)
   }

   #[must_use]
   pub fn number(&self, field: u64) -> Option<u64> {
      self.all(field).rev().find_map(|value| {
         match value {
            Value::Number(number) => Some(*number),
            Value::Bytes(_) => None,
         }
      })
   }

   #[must_use]
   pub fn bytes(&self, field: u64) -> Option<&'a [u8]> {
      self.all(field).rev().find_map(|value| {
         match value {
            Value::Bytes(bytes) => Some(*bytes),
            Value::Number(_) => None,
         }
      })
   }

   #[must_use]
   pub fn text(&self, field: u64) -> Option<String> {
      let bytes = self.bytes(field)?;
      Some(String::from_utf8_lossy(bytes).into_owned())
   }

   #[must_use]
   pub fn part(&self, field: u64) -> Option<Self> {
      Self::read(self.bytes(field)?)
   }

   #[must_use]
   pub fn part_number(&self, field: u64) -> Option<u64> {
      self.part(field).map(|part| part.number(1).unwrap_or(0))
   }

   #[must_use]
   pub fn ids(&self, field: u64) -> Vec<u64> {
      let mut ids = Vec::new();
      for value in self.all(field) {
         match value {
            Value::Number(id) => ids.push(*id),
            Value::Bytes(packed) if packed.len().is_multiple_of(8) => {
               ids.extend(packed.chunks(8).map(whole));
            },
            Value::Bytes(_) => {},
         }
      }
      ids
   }
}

pub async fn my_settings() -> Option<Vec<u8>> {
   coding::from_base64(&my_settings_text().await?)
}

pub async fn my_settings_text() -> Option<String> {
   let answer = rest::get(MY_SETTINGS.to_owned()).await;
   match answer {
      Ok(answer) if answer.went_well() => answer.body.tree()?.text("settings"),
      Ok(answer) => {
         app::warn(&format!(
            "reading your settings: Discord answered {}",
            answer.status
         ));
         None
      },
      Err(trouble) => {
         app::warn(&format!("reading your settings: {}", trouble.name()));
         None
      },
   }
}

pub fn open<T>(letters: &str, read: impl FnOnce(&Proto) -> T) -> Option<T> {
   let bytes = coding::from_base64(letters)?;
   Proto::read(&bytes).map(|proto| read(&proto))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn fields_are_found_by_their_number() {
      let bytes = [
         0x08, 0x96, 0x01, 0x12, 0x03, 0x0A, 0x01, b'v', 0x08, 0x02, 0x1D, 1, 0, 0, 0,
      ];
      let proto = Proto::read(&bytes).expect("a whole message");
      assert_eq!(proto.number(1), Some(2));
      assert_eq!(proto.ids(1), [150, 2]);
      assert_eq!(proto.number(3), Some(1));
      assert_eq!(
         proto.part(2).and_then(|part| part.text(1)).as_deref(),
         Some("v")
      );
      assert!(proto.bytes(1).is_none() && proto.number(2).is_none() && proto.part(9).is_none());
   }

   #[test]
   fn ids_come_one_by_one_or_packed() {
      let mut bytes = vec![0x19];
      bytes.extend(7u64.to_le_bytes());
      bytes.extend([0x1A, 16]);
      bytes.extend(u64::MAX.to_le_bytes());
      bytes.extend(9u64.to_le_bytes());
      let proto = Proto::read(&bytes).expect("a whole message");
      assert_eq!(proto.ids(3), [7, u64::MAX, 9]);
   }

   #[test]
   fn a_draft_can_be_read_again() {
      let inner = Draft::default().number(1, 300).bytes(2, "ü");
      let bytes = Draft::default()
         .bytes(900, &inner)
         .fixed(4, u64::MAX)
         .number(7, 0)
         .done();
      let proto = Proto::read(&bytes).expect("a whole message");
      let part = proto.part(900).expect("the inner message");
      assert_eq!(
         (part.number(1), part.text(2)),
         (Some(300), Some("ü".into()))
      );
      assert_eq!(proto.part_number(900), Some(300));
      let copy = Draft::default().rest(&proto, |field| field != 4).done();
      let copy = Proto::read(&copy).expect("a whole message");
      assert_eq!((copy.number(4), copy.number(7)), (None, Some(0)));
      assert_eq!(copy.bytes(900), Some(inner.as_ref()));
   }

   #[test]
   fn a_cut_message_is_no_message() {
      for broken in [
         &[0x08][..],
         &[0x12, 5, 1],
         &[0x19, 1, 2],
         &[0x0B],
         &[0x80; 11],
      ] {
         assert!(Proto::read(broken).is_none(), "{broken:?}");
      }
      assert!(Proto::read(&[]).is_some_and(|proto| proto.ids(1).is_empty()));
      assert_eq!(open("CJYB", |proto| proto.number(1)), Some(Some(150)));
      assert_eq!(open("CA==", |proto| proto.number(1)), None);
   }
}
