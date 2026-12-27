use std::{
   borrow::Cow,
   io::{
      Read,
      Write,
   },
   sync::Arc,
};

use flate2::{
   Compression,
   read::DeflateDecoder,
   write::DeflateEncoder,
};
use serde_json::Value as Json;

const WORTH_PACKING: usize = 4 * 1024;

#[derive(Clone)]
pub(crate) enum Packed {
   Plain(Arc<str>),
   Small { bytes: Arc<[u8]>, len: usize },
}

impl Packed {
   pub(crate) fn plain(text: &str) -> Self {
      Self::Plain(text.into())
   }

   pub(crate) fn worth_packing(&self) -> bool {
      matches!(self, Self::Plain(text) if text.len() >= WORTH_PACKING)
   }

   pub(crate) fn pack(&self) -> Option<Self> {
      let Self::Plain(text) = self else {
         return None;
      };
      let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
      encoder.write_all(text.as_bytes()).ok()?;
      let bytes = encoder.finish().ok()?;
      (bytes.len() < text.len()).then(|| {
         Self::Small {
            bytes: bytes.into(),
            len:   text.len(),
         }
      })
   }

   pub(crate) fn text(&self) -> Option<Cow<'_, str>> {
      match self {
         Self::Plain(text) => Some(Cow::Borrowed(text)),
         Self::Small { bytes, len } => {
            let mut text = String::with_capacity(*len);
            DeflateDecoder::new(&**bytes)
               .read_to_string(&mut text)
               .ok()?;
            Some(Cow::Owned(text))
         },
      }
   }

   pub(crate) fn parse(&self) -> Option<Json> {
      serde_json::from_str(&self.text()?).ok()
   }

   #[cfg(test)]
   fn held(&self) -> usize {
      match self {
         Self::Plain(text) => text.len(),
         Self::Small { bytes, .. } => bytes.len(),
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn packed_text_comes_back_unchanged_and_smaller() {
      let rows = (0..200)
         .map(|row| {
            let name = format!("n\u{e4}me {row} \u{1f384}");
            format!(r#"{{"user":{{"id":"{row}","username":"{name}"}},"roles":[]}}"#)
         })
         .collect::<Vec<_>>();
      let text = format!("[{}]", rows.join(","));
      let plain = Packed::plain(&text);
      assert!(plain.worth_packing());
      let small = plain.pack().unwrap();
      assert!(!small.worth_packing());
      assert!(small.pack().is_none());
      assert!(small.held() * 4 < plain.held());
      assert_eq!(small.text().unwrap(), text);
      assert_eq!(small.parse(), serde_json::from_str(&text).ok());
   }

   #[test]
   fn short_text_stays_as_it_is() {
      assert!(!Packed::plain("{}").worth_packing());
      assert!(Packed::plain("").pack().is_none());
      assert_eq!(Packed::plain("{broken").parse(), None);
   }
}
