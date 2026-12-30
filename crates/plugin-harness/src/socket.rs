use std::io::{
   self,
   Read,
   Write,
};

use base64::{
   Engine as _,
   engine::general_purpose::STANDARD,
};
use serde_json::Value;
use sha1_smol::Sha1;

const HANDSHAKE: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const ZSTD_START: [u8; 6] = [0x28, 0xB5, 0x2F, 0xFD, 0x00, 0x58];
const LARGEST_BLOCK: usize = 128 * 1024;

const WHOLE_BINARY: u8 = 0x82;
const TWO_BYTE_LENGTH: u8 = 126;
const EIGHT_BYTE_LENGTH: u8 = 127;

pub const CLOSE: u8 = 8;

pub fn accept(key: &str) -> String {
   STANDARD.encode(Sha1::from([key, HANDSHAKE].concat()).digest().bytes())
}

fn next<const N: usize>(from: &mut impl Read) -> io::Result<[u8; N]> {
   let mut bytes = [0; N];
   from.read_exact(&mut bytes).map(|()| bytes)
}

pub fn read(from: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
   let [kind, len] = next(from)?;
   let len = match len & 0x7F {
      TWO_BYTE_LENGTH => u16::from_be_bytes(next(from)?).into(),
      EIGHT_BYTE_LENGTH => u64::from_be_bytes(next(from)?),
      len => len.into(),
   };
   let mask: [u8; 4] = next(from)?;
   let mut content = Vec::new();
   if from.take(len).read_to_end(&mut content)? as u64 != len {
      return Err(io::ErrorKind::UnexpectedEof.into());
   }
   for (at, byte) in content.iter_mut().enumerate() {
      *byte ^= mask[at % mask.len()];
   }
   Ok((kind & 0x0F, content))
}

pub struct Sender<W> {
   out:     W,
   started: bool,
}

impl<W: Write> Sender<W> {
   pub const fn new(out: W) -> Self {
      Self {
         out,
         started: false,
      }
   }

   pub fn send(&mut self, frame: &Value) -> io::Result<()> {
      let mut packed = Vec::new();
      if !self.started {
         packed.extend(ZSTD_START);
      }
      for block in frame.to_string().as_bytes().chunks(LARGEST_BLOCK) {
         packed.extend(&(block.len() << 3).to_le_bytes()[..3]);
         packed.extend(block);
      }

      let len = packed.len();
      let mut message = vec![WHOLE_BINARY];
      if len < usize::from(TWO_BYTE_LENGTH) {
         message.extend(&len.to_le_bytes()[..1]);
      } else if let Ok(len) = u16::try_from(len) {
         message.push(TWO_BYTE_LENGTH);
         message.extend(len.to_be_bytes());
      } else {
         message.push(EIGHT_BYTE_LENGTH);
         message.extend((len as u64).to_be_bytes());
      }
      message.append(&mut packed);
      self.out.write_all(&message)?;
      self.started = true;
      Ok(())
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   #[test]
   fn the_handshake_answers_the_example_of_the_standard() {
      assert_eq!(
         accept("dGhlIHNhbXBsZSBub25jZQ=="),
         "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
      );
   }

   #[test]
   fn a_masked_message_is_read_back() {
      let content = b"hello".repeat(60);
      let mut sent = vec![0x81, 0x80 | 126, 1, 44, 1, 2, 3, 4];
      sent.extend(
         content
            .iter()
            .zip([1, 2, 3, 4].iter().cycle())
            .map(|(byte, key)| byte ^ key),
      );
      assert_eq!(read(&mut &sent[..]).unwrap(), (1, content));
      assert!(read(&mut &sent[..100]).is_err());
   }

   #[test]
   fn short_and_long_messages_say_their_length_differently() {
      for (length, bytes) in [(0_u64, 0), (3, 3), (127, 3), (127, 70_000)] {
         let mut sent = vec![0x88, 0x80 | length as u8];
         if length == 127 {
            sent.extend((bytes as u64).to_be_bytes());
         }
         sent.extend([7; 4]);
         sent.resize(sent.len() + bytes, 7 ^ b'x');
         assert_eq!(read(&mut &sent[..]).unwrap(), (CLOSE, vec![b'x'; bytes]));
         sent.pop();
         assert!(read(&mut &sent[..]).is_err(), "{length} {bytes}");
      }
   }

   #[test]
   fn only_the_first_message_opens_the_stream_and_a_long_one_is_cut_into_blocks() {
      let mut sender = Sender::new(Vec::new());
      sender.send(&json!(1)).unwrap();
      assert_eq!(
         sender.out,
         [&[0x82, 10][..], &ZSTD_START, &[8, 0, 0, b'1']].concat()
      );

      sender.out.clear();
      sender.send(&json!("x".repeat(LARGEST_BLOCK))).unwrap();
      let len = LARGEST_BLOCK + 2 + 3 + 3;
      assert_eq!(sender.out[..2], [0x82, 127]);
      assert_eq!(sender.out[2..10], (len as u64).to_be_bytes());
      assert_eq!(sender.out[10..13], [0, 0, 16]);
      assert_eq!(sender.out[13 + LARGEST_BLOCK..], [16, 0, 0, b'x', b'"']);
   }
}
