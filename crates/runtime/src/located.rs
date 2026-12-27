use std::{
   fs,
   io,
   ops::Range,
   path::Path,
   time::UNIX_EPOCH,
};

use phoenix_hook::image::Image;
use serde::Serialize;
use serde_json::Value;

#[must_use]
pub fn stamp(path: &str) -> Option<String> {
   let file = fs::metadata(path).ok()?;
   let changed = file.modified().ok()?;
   let changed = changed.duration_since(UNIX_EPOCH).ok()?.as_nanos();
   Some(format!("{path}:{}:{changed}", file.len()))
}

pub fn save(path: &Path, places: &impl Serialize) -> io::Result<()> {
   crate::atomic_file::replace(path, &serde_json::to_vec(places)?)
}

#[must_use]
pub fn span(image: &Image<'_>) -> Option<(u64, u64)> {
   let parts = image.segments.iter();
   let (start, end) = parts
      .map(|part| (part.addr, part.addr + part.bytes.len()))
      .reduce(|all, part| (all.0.min(part.0), all.1.max(part.1)))?;
   Some((start.try_into().ok()?, end.try_into().ok()?))
}

fn change_numbers(value: &mut Value, change: &dyn Fn(u64) -> Option<u64>) {
   match value {
      Value::Array(items) => {
         items
            .iter_mut()
            .for_each(|item| change_numbers(item, change))
      },
      Value::Object(fields) => {
         fields
            .values_mut()
            .for_each(|field| change_numbers(field, change))
      },
      _ => {
         if let Some(changed) = value.as_u64().and_then(change) {
            *value = changed.into();
         }
      },
   }
}

pub fn rebase(places: &mut Value, old: Range<u64>, moved: u64) {
   change_numbers(places, &|address| {
      old.contains(&address).then(|| address.wrapping_add(moved))
   });
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   #[test]
   fn only_addresses_inside_the_old_image_move() {
      let places = |base: u64| {
         json!({
            "Ok": { "func": base + 0x1000, "offset": 0x88, "none": null },
            "list": [base, base + 0xFFF_FFFF, 0x9_0000_0000_u64, -1, "5368713216"],
         })
      };
      let (old, new) = (0x1_4000_0000, 0x7FF6_0000_0000);
      let mut moved = places(old);
      rebase(&mut moved, old..old + 0x1000_0000, new - old);
      assert_eq!(moved, places(new));
      rebase(&mut moved, new..new + 0x1000_0000, old.wrapping_sub(new));
      assert_eq!(moved, places(old));
   }

   #[test]
   fn saved_places_are_read_back() {
      let file = std::env::temp_dir().join(format!("velacord-places-{}.json", std::process::id()));
      assert_eq!(stamp(file.to_str().unwrap()), None);
      save(&file, &json!({ "a": 1 })).unwrap();
      assert_eq!(fs::read(&file).unwrap(), br#"{"a":1}"#);
      assert!(stamp(file.to_str().unwrap()).unwrap().contains(".json:7:"));
      fs::remove_file(file).unwrap();
   }
}
