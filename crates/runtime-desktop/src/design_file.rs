use std::{
   fs,
   io::{
      Cursor,
      Read as _,
   },
   path::Path,
};

use base64::{
   Engine as _,
   engine::general_purpose::STANDARD,
};
use image::{
   DynamicImage,
   ImageReader,
   Limits,
   codecs::jpeg::JpegEncoder,
   imageops::FilterType,
};
use phoenix_runtime::ImportedDesign;
use serde::{
   Deserialize,
   Serialize,
};

const VERSION: u32 = 1;
const ENDING: &str = "velatheme";
const MOST_FILE: u64 = 64 << 20;
const MOST_DESIGN: usize = 64 << 10;
const MOST_PICTURES: usize = 16;
const MOST_PICTURE: usize = 12 << 20;
const MOST_SIDE: u32 = 8192;
const MOST_MEMORY: u64 = 256 << 20;
const NAME_ROOM: usize = 64;
const WIDEST: u32 = 1920;
const TALLEST: u32 = 1080;
const QUALITY: u8 = 90;
const PREFIX: &str = "background-";

const NOT_OURS: &str = "This file is not a Velacord design.";
const DAMAGED: &str = "This file is damaged. Ask for it to be sent again.";
const TOO_NEW: &str =
   "This design was made with a newer Velacord. Update Velacord, then open it again.";
const TOO_BIG: &str = "This design is too big to open.";
const BAD_PICTURE: &str = "A picture in this file can't be opened, so nothing was imported.";

#[derive(Deserialize)]
struct Head {
   velatheme: u32,
}

#[derive(Deserialize, Serialize)]
struct File {
   velatheme: u32,
   design:    String,
   pictures:  Vec<Packed>,
}

#[derive(Deserialize, Serialize)]
struct Packed {
   name: String,
   data: String,
}

pub fn export(from: &Path, name: &str, design: &str, pictures: &[String]) -> Result<bool, String> {
   let text = pack(from, design, pictures)?;
   let suggested = format!("{}.{ENDING}", file_name(name));
   let Some(chosen) =
      phoenix_ui_desktop::choose_target(&phoenix_ui_desktop::Pick::SAVE_DESIGN, &suggested)
   else {
      return Ok(false);
   };
   let to = if chosen
      .extension()
      .is_some_and(|ending| ending.eq_ignore_ascii_case(ENDING))
   {
      chosen
   } else {
      let mut longer = chosen.into_os_string();
      longer.push(format!(".{ENDING}"));
      let longer = std::path::PathBuf::from(longer);
      if longer.exists() {
         return Err("There is already a file with that name. Choose another one.".to_owned());
      }
      longer
   };
   fs::write(&to, text).map_err(|err| format!("Couldn't save the file: {err}"))?;
   Ok(true)
}

pub fn import(into: &Path) -> Result<Option<ImportedDesign>, String> {
   let Some(from) = phoenix_ui_desktop::choose_path(&phoenix_ui_desktop::Pick::DESIGN) else {
      return Ok(None);
   };
   let unreadable = |err: std::io::Error| format!("Couldn't read the file: {err}");
   let mut bytes = Vec::new();
   fs::File::open(from)
      .map_err(unreadable)?
      .take(MOST_FILE + 1)
      .read_to_end(&mut bytes)
      .map_err(unreadable)?;
   unpack(&bytes, into).map(Some)
}

fn pack(from: &Path, design: &str, pictures: &[String]) -> Result<Vec<u8>, String> {
   if design.len() > MOST_DESIGN || pictures.len() > MOST_PICTURES {
      return Err("This design is too big to save.".to_owned());
   }
   let mut packed = Vec::<Packed>::with_capacity(pictures.len());
   for name in pictures {
      if packed.iter().any(|known| known.name == *name) {
         continue;
      }
      if !plain_name(name) {
         return Err("A picture has a name that can't be saved.".to_owned());
      }
      let missing = "A picture of this design is missing. Choose it again, then save.";
      let bytes = fs::read(from.join(name)).map_err(|_err| missing.to_owned())?;
      let bytes = if made_here(name) {
         bytes
      } else {
         jpeg(&decode(&bytes).map_err(|_err| missing.to_owned())?)?
      };
      if bytes.len() > MOST_PICTURE {
         return Err("A picture of this design is too big to save.".to_owned());
      }
      packed.push(Packed {
         name: name.clone(),
         data: STANDARD.encode(bytes),
      });
   }
   let text = serde_json::to_vec(&File {
      velatheme: VERSION,
      design:    design.to_owned(),
      pictures:  packed,
   })
   .map_err(|err| err.to_string())?;
   if text.len() as u64 > MOST_FILE {
      return Err("This design is too big to save.".to_owned());
   }
   Ok(text)
}

fn unpack(bytes: &[u8], into: &Path) -> Result<ImportedDesign, String> {
   if bytes.len() as u64 > MOST_FILE {
      return Err(TOO_BIG.to_owned());
   }
   let head = serde_json::from_slice::<Head>(bytes).map_err(|err| {
      if err.is_eof() && !bytes.is_empty() {
         DAMAGED
      } else {
         NOT_OURS
      }
      .to_owned()
   })?;
   if head.velatheme > VERSION {
      return Err(TOO_NEW.to_owned());
   }
   if head.velatheme == 0 {
      return Err(NOT_OURS.to_owned());
   }
   let file = serde_json::from_slice::<File>(bytes).map_err(|_err| DAMAGED.to_owned())?;
   if file.design.len() > MOST_DESIGN || file.pictures.len() > MOST_PICTURES {
      return Err(TOO_BIG.to_owned());
   }
   let mut ready = Vec::<(String, String, Vec<u8>)>::with_capacity(file.pictures.len());
   for picture in file.pictures {
      if !plain_name(&picture.name) || ready.iter().any(|(name, ..)| *name == picture.name) {
         return Err(DAMAGED.to_owned());
      }
      if picture.data.len() > MOST_PICTURE.div_ceil(3) * 4 {
         return Err(TOO_BIG.to_owned());
      }
      let data = STANDARD
         .decode(picture.data)
         .map_err(|_err| DAMAGED.to_owned())?;
      let shown = decode(&data).map_err(|_err| BAD_PICTURE.to_owned())?;
      let data = jpeg(&shown)?;
      let stored = format!("{PREFIX}{:08x}.jpg", crc32fast::hash(&data));
      ready.push((picture.name, stored, data));
   }
   store(into, &ready)?;
   Ok(ImportedDesign {
      design:   file.design,
      pictures: ready
         .into_iter()
         .map(|(name, stored, _)| (name, stored))
         .collect(),
   })
}

fn store(into: &Path, ready: &[(String, String, Vec<u8>)]) -> Result<(), String> {
   let failed = |err: std::io::Error| format!("The pictures could not be saved: {err}");
   if ready.is_empty() {
      return Ok(());
   }
   fs::create_dir_all(into).map_err(failed)?;
   let mut written = Vec::new();
   for (_, stored, data) in ready {
      let path = into.join(stored);
      if path.exists() {
         continue;
      }
      written.push(path.clone());
      if let Err(err) = fs::write(&path, data) {
         for path in written {
            if let Err(err) = fs::remove_file(&path) {
               log::warn!("design file: a picture stays behind: {err}");
            }
         }
         return Err(failed(err));
      }
   }
   Ok(())
}

fn decode(bytes: &[u8]) -> Result<DynamicImage, String> {
   let mut reader = ImageReader::new(Cursor::new(bytes))
      .with_guessed_format()
      .map_err(|err| err.to_string())?;
   let mut limits = Limits::default();
   limits.max_image_width = Some(MOST_SIDE);
   limits.max_image_height = Some(MOST_SIDE);
   limits.max_alloc = Some(MOST_MEMORY);
   reader.limits(limits);
   let picture = reader.decode().map_err(|err| err.to_string())?;
   if picture.width() <= WIDEST && picture.height() <= TALLEST {
      Ok(picture)
   } else {
      Ok(picture.resize(WIDEST, TALLEST, FilterType::CatmullRom))
   }
}

fn jpeg(picture: &DynamicImage) -> Result<Vec<u8>, String> {
   let mut bytes = Vec::new();
   JpegEncoder::new_with_quality(&mut bytes, QUALITY)
      .encode_image(&picture.to_rgb8())
      .map_err(|err| err.to_string())?;
   Ok(bytes)
}

fn plain_name(name: &str) -> bool {
   !name.is_empty()
      && name.len() <= NAME_ROOM
      && !name.starts_with('.')
      && !name.ends_with('.')
      && name
         .bytes()
         .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn made_here(name: &str) -> bool {
   name
      .strip_prefix(PREFIX)
      .and_then(|rest| rest.strip_suffix(".jpg"))
      .is_some_and(|hash| hash.len() == 8 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn file_name(name: &str) -> String {
   const RESERVED: [&str; 4] = ["con", "prn", "aux", "nul"];
   let clean = name
      .chars()
      .map(|letter| {
         if letter.is_alphanumeric() || matches!(letter, '-' | '_' | ' ') {
            letter
         } else {
            ' '
         }
      })
      .take(NAME_ROOM)
      .collect::<String>();
   let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
   let low = clean.to_ascii_lowercase();
   let port = low.len() == 4 && (low.starts_with("com") || low.starts_with("lpt"));
   if clean.is_empty() || port || RESERVED.contains(&low.as_str()) {
      "My design".to_owned()
   } else {
      clean
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   struct Folder(std::path::PathBuf);

   impl Folder {
      fn new(name: &str) -> Self {
         let path =
            std::env::temp_dir().join(format!("velacord-design-{}-{name}", std::process::id()));
         let _ = fs::remove_dir_all(&path);
         fs::create_dir_all(&path).expect("test folder");
         Self(path)
      }

      fn files(&self) -> usize {
         fs::read_dir(&self.0).expect("test folder").count()
      }
   }

   impl Drop for Folder {
      fn drop(&mut self) {
         let _ = fs::remove_dir_all(&self.0);
      }
   }

   fn picture(wide: u32, tall: u32) -> Vec<u8> {
      jpeg(&DynamicImage::new_rgb8(wide, tall)).expect("jpeg")
   }

   fn file(design: &str, pictures: &[(&str, &[u8])]) -> Vec<u8> {
      serde_json::to_vec(&File {
         velatheme: VERSION,
         design:    design.to_owned(),
         pictures:  pictures
            .iter()
            .map(|(name, data)| {
               Packed {
                  name: (*name).to_owned(),
                  data: STANDARD.encode(data),
               }
            })
            .collect(),
      })
      .expect("json")
   }

   fn refused(bytes: &[u8], folder: &Folder) -> String {
      let err = unpack(bytes, &folder.0).expect_err("refused");
      assert_eq!(folder.files(), 0, "{err}");
      err
   }

   #[test]
   fn a_design_comes_back_with_its_pictures() {
      let (from, into) = (Folder::new("from"), Folder::new("into"));
      fs::write(from.0.join("background-0011aabb.jpg"), picture(64, 32)).expect("write");
      fs::write(from.0.join("own.png"), picture(16, 16)).expect("write");
      let names = ["background-0011aabb.jpg", "own.png", "own.png"].map(str::to_owned);
      let packed = pack(&from.0, "VELA3 night", &names).expect("pack");
      let found = unpack(&packed, &into.0).expect("unpack");
      assert_eq!(found.design, "VELA3 night");
      assert_eq!(found.pictures.len(), 2);
      for (_, stored) in &found.pictures {
         assert!(made_here(stored), "{stored}");
         assert!(decode(&fs::read(into.0.join(stored)).expect("read")).is_ok());
      }
      assert_eq!(found.pictures[0].0, "background-0011aabb.jpg");
   }

   #[test]
   fn the_file_holds_no_folders() {
      let from = Folder::new("private");
      fs::write(from.0.join("background-0011aabb.jpg"), picture(8, 8)).expect("write");
      let packed = pack(&from.0, "x", &["background-0011aabb.jpg".to_owned()]).expect("pack");
      let text = String::from_utf8(packed).expect("text");
      assert!(!text.contains("velacord-design-"));
      assert_eq!(text.matches("\":").count(), 5);
   }

   #[test]
   fn a_missing_picture_or_a_path_is_not_saved() {
      let from = Folder::new("missing");
      assert!(pack(&from.0, "x", &["background-00000000.jpg".to_owned()]).is_err());
      assert!(pack(&from.0, "x", &["../secret.txt".to_owned()]).is_err());
      assert!(pack(&from.0, &"x".repeat(MOST_DESIGN + 1), &[]).is_err());
      fs::write(from.0.join("notes.txt"), "no picture").expect("write");
      assert!(pack(&from.0, "x", &["notes.txt".to_owned()]).is_err());
   }

   #[test]
   fn broken_files_are_refused() {
      let into = Folder::new("broken");
      for bytes in [
         &b""[..],
         b"hello",
         b"\x89PNG\r\n",
         b"[]",
         b"{}",
         b"{\"velatheme\":0}",
         b"null",
      ] {
         assert_eq!(refused(bytes, &into), NOT_OURS);
      }
      let whole = file("x", &[("a.jpg", &picture(8, 8))]);
      for end in (1..whole.len()).step_by(7) {
         refused(&whole[..end], &into);
      }
      assert_eq!(refused(b"{\"velatheme\":1}", &into), DAMAGED);
      assert_eq!(refused(&b"[".repeat(100_000), &into), NOT_OURS);
   }

   #[test]
   fn a_newer_file_asks_for_an_update() {
      let into = Folder::new("newer");
      assert_eq!(refused(b"{\"velatheme\":2,\"layers\":[]}", &into), TOO_NEW);
   }

   #[test]
   fn oversized_files_are_refused() {
      let into = Folder::new("oversized");
      assert_eq!(
         refused(&file(&"x".repeat(MOST_DESIGN + 1), &[]), &into),
         TOO_BIG
      );
      let small = picture(8, 8);
      let names = (0..=MOST_PICTURES)
         .map(|at| format!("{at}.jpg"))
         .collect::<Vec<_>>();
      let many = names
         .iter()
         .map(|name| (name.as_str(), small.as_slice()))
         .collect::<Vec<_>>();
      assert_eq!(refused(&file("x", &many), &into), TOO_BIG);
      assert_eq!(
         refused(&file("x", &[("a.jpg", &vec![0; MOST_PICTURE + 3])]), &into),
         TOO_BIG
      );
      let huge = picture(9000, 2);
      assert_eq!(refused(&file("x", &[("a.jpg", &huge)]), &into), BAD_PICTURE);
   }

   #[test]
   fn malicious_names_and_pictures_are_refused() {
      let into = Folder::new("malicious");
      let good = picture(8, 8);
      for name in [
         "../a.jpg",
         "..\\a.jpg",
         "C:\\a.jpg",
         "/a.jpg",
         "a/b.jpg",
         ".hidden",
         "",
         "a\0.jpg",
      ] {
         assert_eq!(
            refused(&file("x", &[(name, &good)]), &into),
            DAMAGED,
            "{name}"
         );
      }
      assert_eq!(
         refused(&file("x", &[("a.jpg", &good), ("a.jpg", &good)]), &into),
         DAMAGED
      );
      let program = file("x", &[
         ("ok.jpg", &good),
         ("a.jpg", b"MZ this is a program"),
      ]);
      assert_eq!(refused(&program, &into), BAD_PICTURE);
   }

   #[test]
   fn what_is_hidden_behind_a_picture_is_dropped() {
      let into = Folder::new("hidden");
      let mut data = picture(8, 8);
      data.extend_from_slice(b"<script>hidden</script>");
      let found = unpack(&file("x", &[("a.jpg", &data)]), &into.0).expect("unpack");
      let stored = fs::read(into.0.join(&found.pictures[0].1)).expect("read");
      assert!(!stored.windows(6).any(|part| part == b"script"));
   }

   #[test]
   fn file_names_are_safe() {
      assert_eq!(file_name("Night: blue/red?"), "Night blue red");
      assert_eq!(file_name("..\\..\\"), "My design");
      assert_eq!(file_name("NUL"), "My design");
      assert_eq!(file_name("com1"), "My design");
      assert_eq!(file_name(""), "My design");
   }
}
