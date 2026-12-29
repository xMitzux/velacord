use std::{
   collections::HashSet,
   fs,
   io::Cursor,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Mutex,
      PoisonError,
      RwLock,
   },
};

use image::{
   ImageFormat,
   RgbaImage,
};

const PACKAGE: &str = "https://cdn.jsdelivr.net/npm/emoji-datasource-apple@16.0.0";
const READY: &str = "ready";
const CELL: u32 = 66;
const PICTURE: u32 = 64;
const LONGEST_NAME: usize = 96;

static DIR: RwLock<Option<PathBuf>> = RwLock::new(None);
static SHEET: Mutex<Option<Sheet>> = Mutex::new(None);

struct Sheet {
   at:      usize,
   shipped: Vec<u8>,
   off:     bool,
}

pub fn install(image: &phoenix_hook::image::Image<'static>, ix: &crate::located::LazyMap<'_>) {
   if !crate::X86_CODE {
      return;
   }
   let found = crate::located::get("svg::emoji_sheet_url", || {
      phoenix_sigs::locate::svg::emoji_sheet_url(ix)
   });
   let at = match found {
      Ok(at) => at,
      Err(err) => {
         log::warn!("emoji style: {err}, the emoji picker keeps its own pictures");
         return;
      },
   };
   let Some(shipped) = image.read(at, phoenix_sigs::locate::X86_RETURN_FALSE.len()) else {
      log::warn!("emoji style: the emoji sheet lookup @ {at:#x} can't be read");
      return;
   };
   *SHEET.lock().unwrap_or_else(PoisonError::into_inner) = Some(Sheet {
      at,
      shipped: shipped.to_vec(),
      off: false,
   });
   log::info!("emoji style: found the emoji sheet lookup @ {at:#x}");
}

pub fn supported() -> bool {
   crate::icons::ready()
      && SHEET
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .is_some()
}

pub fn set(dir: &Path) -> Result<(), String> {
   if !supported() {
      return Err("Emoji styles can't be changed in this Discord version yet.".to_owned());
   }
   if !dir.join(READY).is_file() {
      return Err("The emoji pictures are not downloaded yet.".to_owned());
   }
   *DIR.write().unwrap_or_else(PoisonError::into_inner) = Some(dir.to_path_buf());
   sheets(false);
   Ok(())
}

pub fn clear() {
   *DIR.write().unwrap_or_else(PoisonError::into_inner) = None;
   sheets(true);
}

fn sheets(on: bool) {
   let mut held = SHEET.lock().unwrap_or_else(PoisonError::into_inner);
   let Some(sheet) = held.as_mut() else {
      return;
   };
   if sheet.off != on {
      return;
   }
   let Some(state) = phoenix_runtime::state() else {
      return;
   };
   let code: &[u8] = if on {
      &sheet.shipped
   } else {
      &phoenix_sigs::locate::X86_RETURN_FALSE
   };
   match unsafe { state.image.write_code(sheet.at, code) } {
      Ok(()) => sheet.off = !on,
      Err(err) => log::warn!("emoji style: {err}"),
   }
}

pub fn picture(path: &str) -> Option<Vec<u8>> {
   let name = path.strip_prefix("emoji/")?.strip_suffix(".svg")?;
   if name.is_empty()
      || name.len() > LONGEST_NAME
      || !name
         .bytes()
         .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
   {
      return None;
   }
   let dir = DIR.read().unwrap_or_else(PoisonError::into_inner).clone()?;
   fs::read(dir.join(format!("{name}.png"))).ok()
}

pub fn prepare(dir: &Path) -> Result<u32, String> {
   if let Ok(count) = fs::read_to_string(dir.join(READY))
      && let Ok(count) = count.trim().parse()
   {
      return Ok(count);
   }
   let list = fetch(&format!("{PACKAGE}/emoji.json"))?;
   let list: Vec<serde_json::Value> = serde_json::from_slice(&list)
      .map_err(|_| "The emoji list could not be read. Try again later.".to_owned())?;
   let sheet = fetch(&format!("{PACKAGE}/img/apple/sheets/64.png"))?;
   let sheet = image::load_from_memory_with_format(&sheet, ImageFormat::Png)
      .map_err(|_| "The emoji pictures could not be read. Try again later.".to_owned())?
      .into_rgba8();
   fs::create_dir_all(dir).map_err(|err| format!("The emoji folder could not be made: {err}"))?;
   let mut count = 0;
   for entry in &list {
      for (code, x, y) in places(entry) {
         if write(dir, &sheet, &code, x, y)? {
            count += 1;
         }
      }
   }
   if count == 0 {
      return Err("No emoji pictures were found. Try again later.".to_owned());
   }
   fs::write(dir.join(READY), count.to_string())
      .map_err(|err| format!("The emoji folder could not be written: {err}"))?;
   Ok(count)
}

fn fetch(url: &str) -> Result<Vec<u8>, String> {
   phoenix_runtime::fetch::get_with(url, vec![("User-Agent".to_owned(), "Velacord".to_owned())])
      .map_err(|_| {
         "The emoji pictures could not be downloaded. Check your connection and try again."
            .to_owned()
      })
}

fn places(entry: &serde_json::Value) -> Vec<(String, u32, u32)> {
   let mut found = Vec::new();
   let mut add = |item: &serde_json::Value, code: Option<&str>| {
      if item
         .get("has_img_apple")
         .and_then(serde_json::Value::as_bool)
         != Some(true)
      {
         return;
      }
      let (Some(code), Some(x), Some(y)) = (
         code,
         item.get("sheet_x").and_then(serde_json::Value::as_u64),
         item.get("sheet_y").and_then(serde_json::Value::as_u64),
      ) else {
         return;
      };
      if let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) {
         found.push((code.to_owned(), x, y));
      }
   };
   let unified = entry.get("unified").and_then(serde_json::Value::as_str);
   add(entry, unified);
   add(
      entry,
      entry
         .get("non_qualified")
         .and_then(serde_json::Value::as_str),
   );
   if let Some(skins) = entry
      .get("skin_variations")
      .and_then(serde_json::Value::as_object)
   {
      for skin in skins.values() {
         add(
            skin,
            skin.get("unified").and_then(serde_json::Value::as_str),
         );
      }
   }
   found
}

fn names(code: &str) -> Vec<String> {
   let code = code.to_ascii_lowercase();
   let mut names = HashSet::new();
   for code in [code.as_str(), code.strip_prefix("00").unwrap_or(&code)] {
      names.insert(code.to_owned());
      if !code.contains("200d") {
         names.insert(
            code
               .split('-')
               .filter(|part| *part != "fe0f")
               .collect::<Vec<_>>()
               .join("-"),
         );
      }
   }
   names
      .into_iter()
      .filter(|name| !name.is_empty() && name.len() <= LONGEST_NAME)
      .collect()
}

fn write(dir: &Path, sheet: &RgbaImage, code: &str, x: u32, y: u32) -> Result<bool, String> {
   let (left, top) = (x * CELL + 1, y * CELL + 1);
   if left + PICTURE > sheet.width() || top + PICTURE > sheet.height() {
      return Ok(false);
   }
   let picture = image::imageops::crop_imm(sheet, left, top, PICTURE, PICTURE).to_image();
   let mut png = Vec::new();
   picture
      .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
      .map_err(|_| "An emoji picture could not be saved.".to_owned())?;
   for name in names(code) {
      fs::write(dir.join(format!("{name}.png")), &png)
         .map_err(|err| format!("The emoji folder could not be written: {err}"))?;
   }
   Ok(true)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn names_follow_discords_files() {
      let mut heart = names("2764-FE0F");
      heart.sort();
      assert_eq!(heart, ["2764", "2764-fe0f"]);
      let mut keycap = names("0031-FE0F-20E3");
      keycap.sort();
      assert_eq!(keycap, [
         "0031-20e3",
         "0031-fe0f-20e3",
         "31-20e3",
         "31-fe0f-20e3"
      ]);
      assert_eq!(names("1F468-200D-1F692"), ["1f468-200d-1f692"]);
   }

   #[test]
   fn pictures_only_come_from_emoji_paths() {
      assert!(picture("icons/x.svg").is_none());
      assert!(picture("emoji/../x.svg").is_none());
      assert!(picture("emoji/1f602.png").is_none());
   }
}
