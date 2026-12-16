use std::{
   fs,
   io::Cursor,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Mutex,
      PoisonError,
      mpsc,
   },
   time::SystemTime,
};

use image::{
   DynamicImage,
   ImageReader,
   Limits,
   codecs::jpeg::JpegEncoder,
   imageops::{
      self,
      FilterType,
   },
};
use phoenix_runtime::Picture;

const WIDEST: u32 = 1920;
const TALLEST: u32 = 1080;
const MOST_SIDE: u32 = 16_384;
const MOST_MEMORY: u64 = 1 << 30;
const MOST_FILE: u64 = 64 << 20;
const QUALITY: u8 = 90;
const MOST_ZOOM: f32 = 4.0;
const MOST_BLUR: f32 = 40.0;
const SHRINK: u32 = 4;
const PREFIX: &str = "background-";

#[derive(Clone)]
struct Shown {
   url:      String,
   strength: f32,
}

static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);
static NEXT: Mutex<Option<Option<Picture>>> = Mutex::new(None);
static WORKER: Mutex<Option<mpsc::Sender<()>>> = Mutex::new(None);

pub fn shown() -> Option<(String, f32)> {
   SHOWN
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .map(|shown| (shown.url.clone(), shown.strength))
}

pub fn show(picture: Option<Picture>) {
   *NEXT.lock().unwrap_or_else(PoisonError::into_inner) = Some(picture);
   let mut worker = WORKER.lock().unwrap_or_else(PoisonError::into_inner);
   if worker.as_ref().is_some_and(|wake| wake.send(()).is_ok()) {
      return;
   }
   let (wake, woken) = mpsc::channel();
   let started = std::thread::Builder::new()
      .name("velacord-background".to_owned())
      .spawn(move || {
         while woken.recv().is_ok() {
            follow();
         }
      });
   match started {
      Ok(_) => {
         if wake.send(()).is_ok() {
            *worker = Some(wake);
         }
      },
      Err(err) => log::warn!("background picture: {err}"),
   }
}

fn follow() {
   let next = NEXT.lock().unwrap_or_else(PoisonError::into_inner).take();
   let Some(picture) = next else {
      return;
   };
   let shown = picture.and_then(|picture| {
      let made = prepare(&picture).and_then(|name| {
         crate::image_server::url(&name).ok_or_else(|| "the picture can't be served".to_owned())
      });
      match made {
         Ok(url) => Some(Shown {
            url,
            strength: picture.strength.clamp(0.0, 1.0),
         }),
         Err(err) => {
            log::warn!("background picture: {err}");
            None
         },
      }
   });
   *SHOWN.lock().unwrap_or_else(PoisonError::into_inner) = shown;
   crate::accessories::invalidate_discord_windows();
}

pub fn pick(into: &Path) -> Result<Option<String>, String> {
   let Some(from) = phoenix_ui_desktop::pick_path(&phoenix_ui_desktop::Pick::PICTURE) else {
      return Ok(None);
   };
   let picture = fitted(read(&from)?, WIDEST, TALLEST);
   let bytes = jpeg(&picture)?;
   let name = format!("{PREFIX}{:08x}.jpg", crc32fast::hash(&bytes));
   fs::create_dir_all(into).map_err(|err| err.to_string())?;
   fs::write(into.join(&name), bytes).map_err(|err| err.to_string())?;
   Ok(Some(name))
}

fn read(path: &Path) -> Result<DynamicImage, String> {
   let size = fs::metadata(path).map_err(|err| err.to_string())?.len();
   if size > MOST_FILE {
      return Err(format!("the picture file is bigger than {} MB", MOST_FILE >> 20));
   }
   let bytes = fs::read(path).map_err(|err| err.to_string())?;
   let mut reader = ImageReader::new(Cursor::new(bytes))
      .with_guessed_format()
      .map_err(|err| err.to_string())?;
   let mut limits = Limits::default();
   limits.max_image_width = Some(MOST_SIDE);
   limits.max_image_height = Some(MOST_SIDE);
   limits.max_alloc = Some(MOST_MEMORY);
   reader.limits(limits);
   reader.decode().map_err(|err| err.to_string())
}

fn fitted(picture: DynamicImage, wide: u32, tall: u32) -> DynamicImage {
   if picture.width() <= wide && picture.height() <= tall {
      picture
   } else {
      picture.resize(wide, tall, FilterType::CatmullRom)
   }
}

fn jpeg(picture: &DynamicImage) -> Result<Vec<u8>, String> {
   let mut bytes = Vec::new();
   JpegEncoder::new_with_quality(&mut bytes, QUALITY)
      .encode_image(&picture.to_rgb8())
      .map_err(|err| err.to_string())?;
   Ok(bytes)
}

fn prepare(picture: &Picture) -> Result<String, String> {
   let name = cut_name(picture)?;
   let folder = crate::image_server::folder();
   let path = folder.join(&name);
   if path.exists() {
      return Ok(name);
   }
   let source = fitted(read(&picture.file)?, WIDEST, TALLEST);
   let (left, top, wide, tall) = part(source.width(), source.height(), picture);
   let mut cut = source.crop_imm(left, top, wide, tall);
   let blur = picture.blur.clamp(0.0, MOST_BLUR);
   if blur >= 1.0 {
      let small = cut.resize(
         (wide / SHRINK).max(1),
         (tall / SHRINK).max(1),
         FilterType::Triangle,
      );
      #[expect(clippy::cast_precision_loss, reason = "SHRINK is 4")]
      let sigma = blur / SHRINK as f32;
      cut = DynamicImage::ImageRgb8(imageops::fast_blur(&small.to_rgb8(), sigma));
   }
   fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
   fs::write(&path, jpeg(&cut)?).map_err(|err| err.to_string())?;
   forget_others(&folder, &path);
   Ok(name)
}

fn cut_name(picture: &Picture) -> Result<String, String> {
   let changed = fs::metadata(&picture.file)
      .and_then(|meta| meta.modified())
      .map_err(|err| format!("{}: {err}", picture.file.file_name().unwrap_or_default().display()))?
      .duration_since(SystemTime::UNIX_EPOCH)
      .unwrap_or_default();
   let look = format!(
      "{} {} {:.0} {:.2} {:.2} {:.2}",
      picture.file.display(),
      changed.as_nanos(),
      picture.blur,
      picture.zoom,
      picture.across,
      picture.down
   );
   Ok(format!("{PREFIX}{:08x}.jpg", crc32fast::hash(look.as_bytes())))
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_precision_loss,
   clippy::cast_sign_loss,
   reason = "picture sides stay far below 2^24 and every factor is clamped to 0..=1"
)]
fn part(wide: u32, tall: u32, picture: &Picture) -> (u32, u32, u32, u32) {
   let zoom = if picture.zoom.is_finite() {
      picture.zoom.clamp(1.0, MOST_ZOOM)
   } else {
      1.0
   };
   let side = |full: u32| ((full as f32 / zoom) as u32).clamp(1, full);
   let (cut_wide, cut_tall) = (side(wide), side(tall));
   let start = |room: u32, at: f32| {
      let at = if at.is_finite() { at.clamp(0.0, 1.0) } else { 0.5 };
      ((room as f32 * at) as u32).min(room)
   };
   (
      start(wide - cut_wide, picture.across),
      start(tall - cut_tall, picture.down),
      cut_wide,
      cut_tall,
   )
}

fn forget_others(folder: &Path, keep: &Path) {
   let Ok(files) = fs::read_dir(folder) else {
      return;
   };
   for file in files.flatten().map(|file| file.path()) {
      if file != keep && is_background(&file)
         && let Err(err) = fs::remove_file(&file)
      {
         log::warn!("background picture: an old copy stays: {err}");
      }
   }
}

fn is_background(file: &PathBuf) -> bool {
   file
      .file_name()
      .is_some_and(|name| name.to_string_lossy().starts_with(PREFIX))
}

#[cfg(test)]
mod tests {
   use super::*;

   fn picture(zoom: f32, across: f32, down: f32) -> Picture {
      Picture {
         file: PathBuf::new(),
         strength: 1.0,
         blur: 0.0,
         zoom,
         across,
         down,
      }
   }

   #[test]
   fn the_cut_stays_inside_the_picture() {
      assert_eq!(part(1000, 500, &picture(1.0, 1.0, 1.0)), (0, 0, 1000, 500));
      assert_eq!(part(1000, 500, &picture(2.0, 0.5, 1.0)), (250, 250, 500, 250));
      assert_eq!(part(1000, 500, &picture(f32::NAN, 9.0, -1.0)), (0, 0, 1000, 500));
      assert_eq!(part(1, 1, &picture(4.0, 1.0, 1.0)), (0, 0, 1, 1));
   }

   #[test]
   fn big_pictures_shrink_and_small_ones_stay() {
      let big = fitted(DynamicImage::new_rgb8(5000, 1000), WIDEST, TALLEST);
      assert_eq!((big.width(), big.height()), (1920, 384));
      let small = fitted(DynamicImage::new_rgb8(80, 60), WIDEST, TALLEST);
      assert_eq!((small.width(), small.height()), (80, 60));
   }
}
