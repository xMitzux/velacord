use base64::{
   Engine as _,
   engine::general_purpose::STANDARD,
};

use crate::{
   discord::ApiFault,
   proto::{
      Value,
      each,
      text,
   },
};

const SETTINGS: &str = "/users/@me/settings-proto/2";

#[derive(Debug, flub::Error)]
pub enum FavoritesTrouble {
   #[error("getting Discord's settings didn't work")]
   Network,
   #[error("Discord hasn't asked its API for anything so far, so its session isn't known")]
   NoSession,
   #[error("Discord's favorite GIFs can't be read")]
   Unreadable,
}

#[derive(Debug, Default)]
pub struct StarredGif {
   order:      u32,
   pub width:  u32,
   pub height: u32,
   pub src:    String,
   pub url:    String,
}

pub fn gifs_kept() -> Result<Vec<StarredGif>, FavoritesTrouble> {
   #[derive(serde::Deserialize)]
   struct Answer {
      settings: String,
   }

   let platform = crate::platform().ok_or(FavoritesTrouble::NoSession)?;
   let answer = match platform.discord("GET", SETTINGS, Vec::new(), Vec::new()) {
      Ok(answer) if answer.is_success() => answer.body,
      Err(ApiFault::NoSession) => return Err(FavoritesTrouble::NoSession),
      _ => return Err(FavoritesTrouble::Network),
   };
   let read = || {
      let Answer { settings } = serde_json::from_slice(&answer).ok()?;
      gifs(&STANDARD.decode(settings).ok()?)
   };
   let mut gifs = read().ok_or(FavoritesTrouble::Unreadable)?;
   gifs.sort_by_key(|gif| gif.order);
   Ok(gifs)
}

fn gifs(settings: &[u8]) -> Option<Vec<StarredGif>> {
   let mut found = Vec::new();
   each(settings, |number, value| {
      let (2, Value::Bytes(favorites)) = (number, value) else {
         return Some(());
      };
      each(favorites, |number, value| {
         if let (1, Value::Bytes(entry)) = (number, value) {
            found.push(favorite(entry)?);
         }
         Some(())
      })
   })?;
   Some(found)
}

fn favorite(entry: &[u8]) -> Option<StarredGif> {
   let mut url = None;
   let mut gif = StarredGif::default();
   each(entry, |number, value| {
      match (number, value) {
         (1, Value::Bytes(address)) => url = Some(text(address)?),
         (2, Value::Bytes(details)) => {
            each(details, |number, value| {
               match (number, value) {
                  (2, Value::Bytes(address)) => gif.src = text(address)?,
                  (3, Value::Number(width)) => gif.width = width.try_into().ok()?,
                  (4, Value::Number(height)) => gif.height = height.try_into().ok()?,
                  (5, Value::Number(order)) => gif.order = order.try_into().ok()?,
                  _ => {},
               }
               Some(())
            })?;
         },
         _ => {},
      }
      Some(())
   })?;
   gif.url = url?;
   Some(gif)
}

#[cfg(test)]
mod tests {
   use super::*;

   fn field(number: u8, value: &[u8]) -> Vec<u8> {
      let length = u8::try_from(value.len()).unwrap();
      [&[number * 8 + 2, length], value].concat()
   }

   #[test]
   fn favorites_are_read_from_discords_settings() {
      let details = [field(2, b"src"), vec![
         3 * 8,
         0xF4,
         3,
         4 * 8,
         7,
         5 * 8,
         2,
         9 * 8 + 5,
         1,
         2,
         3,
         4,
      ]];
      let entry = [field(1, b"url"), field(2, &details.concat())].concat();
      let settings = [
         field(1, b"??"),
         field(2, &[field(1, &entry), vec![8, 1]].concat()),
      ]
      .concat();
      let found = gifs(&settings).unwrap();
      let [gif] = &found[..] else {
         panic!("{found:?}");
      };
      assert_eq!((&*gif.url, &*gif.src), ("url", "src"));
      assert_eq!((gif.width, gif.height, gif.order), (500, 7, 2));
      for end in 1..settings.len() {
         assert!(gifs(&settings[..end]).is_none_or(|gifs| end == 4 && gifs.is_empty()));
      }
      assert!(gifs(&field(2, &field(1, &field(2, b"")))).is_none());
      assert!(gifs(&[0xFF; 12]).is_none());
   }
}
