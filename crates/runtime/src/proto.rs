pub enum Value<'a> {
   Bytes(&'a [u8]),
   Fixed,
   Number(u64),
}

struct Message<'a> {
   rest: &'a [u8],
}

impl<'a> Message<'a> {
   fn take(&mut self, length: usize) -> Option<&'a [u8]> {
      self.rest.split_off(..length)
   }

   fn number(&mut self) -> Option<u64> {
      let mut number = 0;
      for place in 0..10 {
         let byte = *self.rest.split_off_first()?;
         number |= u64::from(byte & 0x7F) << (7 * place);
         if byte < 0x80 {
            return Some(number);
         }
      }
      None
   }

   fn field(&mut self) -> Option<(u64, Value<'a>)> {
      let key = self.number()?;
      let value = match key % 8 {
         0 => Value::Number(self.number()?),
         1 => self.take(8).map(|_| Value::Fixed)?,
         2 => {
            let length = self.number()?.try_into().ok()?;
            Value::Bytes(self.take(length)?)
         },
         5 => self.take(4).map(|_| Value::Fixed)?,
         _ => return None,
      };
      Some((key / 8, value))
   }
}

pub fn each<'a>(
   message: &'a [u8],
   mut read: impl FnMut(u64, Value<'a>) -> Option<()>,
) -> Option<()> {
   let mut message = Message { rest: message };
   while !message.rest.is_empty() {
      let (number, value) = message.field()?;
      read(number, value)?;
   }
   Some(())
}

pub fn text(bytes: &[u8]) -> Option<String> {
   str::from_utf8(bytes).ok().map(str::to_owned)
}
