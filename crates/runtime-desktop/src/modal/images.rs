use std::{
   collections::HashMap,
   fs,
   sync::{
      LazyLock,
      Mutex,
   },
};

use base64::{
   Engine as _,
   engine::general_purpose::STANDARD,
};

use crate::{
   image_server,
   switches::locked,
};

type Key = (usize, u64);

fn mixed(bytes: &[u8]) -> u64 {
   const START: u64 = 0xCBF2_9CE4_8422_2325;
   const STEP: u64 = 0x0100_0000_01B3;
   bytes.iter().fold(START, |sum, byte| {
      (sum ^ u64::from(*byte)).wrapping_mul(STEP)
   })
}

fn key(address: &str) -> Option<Key> {
   let bytes = address.as_bytes();
   let (first, last) = (bytes.first_chunk::<256>()?, bytes.last_chunk::<1024>()?);
   Some((bytes.len(), mixed(first) ^ mixed(last).rotate_left(1)))
}

fn ending(kind: &str) -> &str {
   const LONGEST: usize = 16;
   let is_plain = |ending: &&str| {
      let mut letters = ending.bytes();
      (1..=LONGEST).contains(&ending.len())
         && letters.all(|letter| letter.is_ascii_alphanumeric() || b"+-".contains(&letter))
   };
   kind
      .strip_prefix("image/")
      .filter(is_plain)
      .unwrap_or("bin")
}

fn keep(address: &str, (len, sum): Key) -> Option<String> {
   let (head, body) = address.strip_prefix("data:")?.split_once(',')?;
   let kind = head.split(';').next()?;
   let name = format!("{len:x}-{sum:x}.{}", ending(kind));
   let picture = STANDARD.decode(body).ok()?;
   let folder = image_server::folder();
   let path = folder.join(&name);
   if !path.exists() {
      let written = fs::create_dir_all(&folder).and_then(|()| fs::write(&path, picture));
      if let Err(err) = written {
         log::warn!("desktop modal: {}: {err}", path.display());
         return None;
      }
   }
   image_server::url(&name)
}

pub fn served(address: &str) -> Option<String> {
   const LONGEST_INLINE: usize = 8 << 10;
   static KEPT: LazyLock<Mutex<HashMap<Key, Option<String>>>> = LazyLock::new(Mutex::default);
   if address.len() < LONGEST_INLINE || !address.starts_with("data:") {
      return None;
   }
   let key = key(address)?;
   let mut kept = locked(&KEPT);
   kept
      .entry(key)
      .or_insert_with(|| keep(address, key))
      .clone()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_kind_never_leaves_the_folder() {
      for (kind, wanted) in [
         ("image/png", "png"),
         ("image/svg+xml", "svg+xml"),
         ("image/x-icon", "x-icon"),
         ("image/x/../../../name.txt", "bin"),
         ("image/..\\name", "bin"),
         ("image/png.exe", "bin"),
         ("image/png:stream", "bin"),
         ("image/..", "bin"),
         ("image/sixteen-letters1", "sixteen-letters1"),
         ("image/sixteen-letters12", "bin"),
         ("image/", "bin"),
         ("text/html", "bin"),
         ("", "bin"),
      ] {
         assert_eq!(ending(kind), wanted, "{kind}");
      }
   }

   #[test]
   fn only_long_pictures_in_text_are_kept() {
      assert_eq!(served("data:image/png;base64,AAAA"), None);
      assert_eq!(served(&"https://example.com/".repeat(1000)), None);
      let broken = format!("data:image/png;base64,{}", "?".repeat(9000));
      assert_eq!(served(&broken), None);
   }

   #[test]
   fn pictures_of_the_same_length_stay_apart() {
      let picture = |start: &str, end: &str| format!("{start}{}{end}", "A".repeat(2000));
      let keys = [("a", "a"), ("b", "a"), ("a", "b")].map(|(start, end)| key(&picture(start, end)));
      assert!(keys.iter().all(Option::is_some));
      assert!(keys[0] != keys[1] && keys[0] != keys[2] && keys[1] != keys[2]);
   }
}
