use std::{
   fs,
   io::Cursor,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Arc,
      Mutex,
      PoisonError,
      atomic::{
         AtomicBool,
         Ordering,
      },
      mpsc,
   },
   time::{
      Duration,
      Instant,
      SystemTime,
   },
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
use phoenix_runtime::{
   Picture,
   ScreenPart,
};

const WIDEST: u32 = 1920;
const TALLEST: u32 = 1080;
const MOST_SIDE: u32 = 16_384;
const MOST_MEMORY: u64 = 1 << 30;
const MOST_FILE: u64 = 64 << 20;
const QUALITY: u8 = 90;
const MOST_ZOOM: f32 = 4.0;
const MOST_BLUR: f32 = 40.0;
const SHRINK: u32 = 4;
const SHARP: f32 = 1.25;
const STEP: f32 = 32.0;
const MOST_GROWTH: f32 = 1.3;
const LEAST_USE: f32 = 0.4;
const QUIET: Duration = Duration::from_millis(200);
const LONGEST_WAIT: Duration = Duration::from_secs(1);
const LEAVE: Duration = Duration::from_secs(1);
const PREFIX: &str = "background-";

#[derive(Clone)]
pub struct Shown {
   pub url:      Arc<str>,
   pub strength: f32,
   spot:         Option<Spot>,
}

#[derive(Clone, Copy)]
struct Spot {
   zoom:   f32,
   across: f32,
   down:   f32,
   shape:  f32,
}

impl Shown {
   pub fn place(&self, [wide, tall]: [f32; 2]) -> Option<[f32; 4]> {
      let spot = self.spot?;
      let full_wide = wide.max(tall * spot.shape) * spot.zoom;
      let full_tall = full_wide / spot.shape;
      Some([
         (wide - full_wide) * spot.across,
         (tall - full_tall) * spot.down,
         full_wide,
         full_tall,
      ])
   }

   pub fn window_place(&self) -> Option<[f32; 4]> {
      let spot = self.spot.filter(|spot| spot.zoom > 1.0)?;
      let room = 1.0 - spot.zoom;
      Some([room * spot.across, room * spot.down, spot.zoom, spot.zoom])
   }
}

#[derive(Clone, PartialEq)]
pub struct Cut {
   pub part:    ScreenPart,
   pub picture: Picture,
   pub area:    [u32; 2],
   pub round:   bool,
}

#[derive(Clone, Default, PartialEq)]
struct Wanted {
   window: Option<Picture>,
   parts:  Vec<Cut>,
}

static SHOWN: Mutex<Vec<(Option<ScreenPart>, Shown)>> = Mutex::new(Vec::new());
static WANTED: Mutex<Option<Wanted>> = Mutex::new(None);
static FOLLOWED: AtomicBool = AtomicBool::new(true);
static WORKER: Mutex<Option<mpsc::Sender<()>>> = Mutex::new(None);

pub fn shown(part: Option<ScreenPart>) -> Option<Shown> {
   SHOWN
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .find(|(known, _)| *known == part)
      .map(|(_, shown)| shown.clone())
}

pub fn is_shown(part: ScreenPart) -> bool {
   SHOWN
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .any(|(known, _)| *known == Some(part))
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "both sides are clamped to the biggest picture"
)]
pub fn area(wide: f32, tall: f32) -> [u32; 2] {
   [(wide, WIDEST), (tall, TALLEST)].map(|(side, most)| {
      ((side * SHARP / STEP).ceil().min(100.0) as u32 * STEP as u32).clamp(STEP as u32, most)
   })
}

pub fn show(picture: Option<Picture>) {
   want(|wanted| wanted.window = picture);
}

pub fn show_parts(mut parts: Vec<Cut>) {
   want(|wanted| {
      for cut in &mut parts {
         if let Some(held) = wanted
            .parts
            .iter()
            .find(|held| held.part == cut.part && held.picture == cut.picture && still_fits(held.area, cut.area))
         {
            cut.area = held.area;
         }
      }
      wanted.parts = parts;
   });
}

#[expect(clippy::cast_precision_loss, reason = "both sides are at most 1920")]
fn still_fits(held: [u32; 2], next: [u32; 2]) -> bool {
   let [wide, tall] = [0, 1].map(|side| next[side] as f32 / held[side].max(1) as f32);
   let turned = wide / tall;
   wide.max(tall) <= MOST_GROWTH && (1.0 / MOST_GROWTH..=MOST_GROWTH).contains(&turned) && wide.min(tall) >= LEAST_USE
}

fn want(change: impl FnOnce(&mut Wanted)) {
   let mut held = WANTED.lock().unwrap_or_else(PoisonError::into_inner);
   let mut next = held.clone().unwrap_or_default();
   change(&mut next);
   if held.as_ref() == Some(&next) || (held.is_none() && next == Wanted::default()) {
      return;
   }
   *held = Some(next);
   drop(held);
   FOLLOWED.store(false, Ordering::Release);
   wake();
}

fn wake() {
   let mut worker = WORKER.lock().unwrap_or_else(PoisonError::into_inner);
   if worker.as_ref().is_some_and(|wake| wake.send(()).is_ok()) {
      return;
   }
   let (wake, woken) = mpsc::channel();
   let started = std::thread::Builder::new()
      .name("velacord-background".to_owned())
      .spawn(move || {
         let mut old = Vec::new();
         loop {
            let next = if old.is_empty() {
               woken.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
            } else {
               woken.recv_timeout(LEAVE)
            };
            match next {
               Ok(()) => {
                  let first = Instant::now();
                  while first.elapsed() < LONGEST_WAIT && woken.recv_timeout(QUIET).is_ok() {}
                  forget(std::mem::take(&mut old));
                  old = follow();
               },
               Err(mpsc::RecvTimeoutError::Timeout) => forget(std::mem::take(&mut old)),
               Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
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

#[cfg(x86_desktop)]
fn forget(urls: Vec<Arc<str>>) {
   let shown = SHOWN.lock().unwrap_or_else(PoisonError::into_inner).clone();
   crate::picture_cache::forget(
      urls
         .into_iter()
         .filter(|url| !shown.iter().any(|(_, shown)| shown.url == *url)),
   );
}

#[cfg(not(x86_desktop))]
fn forget(_: Vec<Arc<str>>) {}

fn follow() -> Vec<Arc<str>> {
   if FOLLOWED.swap(true, Ordering::AcqRel) {
      return Vec::new();
   }
   let Some(wanted) = WANTED.lock().unwrap_or_else(PoisonError::into_inner).clone() else {
      return Vec::new();
   };
   let cuts = wanted
      .parts
      .into_iter()
      .map(|cut| (Some(cut.part), cut.picture, Some((cut.area, cut.round))));
   let mut shown = Vec::new();
   let mut names = Vec::new();
   let mut source = None;
   for (part, mut picture, area) in wanted.window.map(|picture| (None, picture, None)).into_iter().chain(cuts) {
      let made = sides(&picture).and_then(|size| {
         let (spot, area) = match area {
            Some((area, true)) => (None, Some(area)),
            area => {
               let spot = spot(&picture, size);
               (picture.zoom, picture.across, picture.down) = (1.0, 0.5, 0.5);
               (Some(spot), Some(level(size, area.map_or([WIDEST, TALLEST], |(area, _)| area), spot.zoom)))
            },
         };
         let name = prepare(&picture, area, &mut source)?;
         let url = crate::image_server::url(&name).ok_or_else(|| "the picture can't be served".to_owned())?;
         Ok((name, url, spot))
      });
      match made {
         Ok((name, url, spot)) => {
            names.push(name);
            shown.push((part, Shown {
               url: url.into(),
               strength: picture.strength.clamp(0.0, 1.0),
               spot,
            }));
         },
         Err(err) => log::warn!("background picture: {err}"),
      }
   }
   forget_others(&crate::image_server::folder(), &names);
   let before = std::mem::replace(
      &mut *SHOWN.lock().unwrap_or_else(PoisonError::into_inner),
      shown.clone(),
   );
   crate::accessories::redraw_all_windows();
   let mut old = before
      .into_iter()
      .map(|(_, before)| before.url)
      .filter(|url| !shown.iter().any(|(_, shown)| shown.url == *url))
      .collect::<Vec<_>>();
   old.sort_unstable();
   old.dedup();
   old
}

pub fn pick(into: &Path) -> Result<Option<String>, String> {
   let Some(from) = phoenix_ui_desktop::choose_path(&phoenix_ui_desktop::Pick::PICTURE) else {
      return Ok(None);
   };
   let picture = fitted(read(&from)?, WIDEST, TALLEST);
   let bytes = jpeg(&picture)?;
   let name = format!("{PREFIX}{:08x}.jpg", crc32fast::hash(&bytes));
   fs::create_dir_all(into).map_err(|err| err.to_string())?;
   fs::write(into.join(&name), bytes).map_err(|err| err.to_string())?;
   Ok(Some(name))
}

#[expect(clippy::cast_precision_loss, reason = "picture sides stay far below 2^24")]
fn sides(picture: &Picture) -> Result<[f32; 2], String> {
   let (wide, tall) = ImageReader::open(&picture.file)
      .and_then(ImageReader::with_guessed_format)
      .map_err(|err| format!("{}: {err}", picture.file.file_name().unwrap_or_default().display()))?
      .into_dimensions()
      .map_err(|err| err.to_string())?;
   let [wide, tall] = [wide.max(1) as f32, tall.max(1) as f32];
   let fit = (WIDEST as f32 / wide).min(TALLEST as f32 / tall).min(1.0);
   Ok([wide * fit, tall * fit])
}

fn spot(picture: &Picture, [wide, tall]: [f32; 2]) -> Spot {
   let part = |at: f32| if at.is_finite() { at.clamp(0.0, 1.0) } else { 0.5 };
   Spot {
      zoom:   if picture.zoom.is_finite() { picture.zoom.clamp(1.0, MOST_ZOOM) } else { 1.0 },
      across: part(picture.across),
      down:   part(picture.down),
      shape:  wide / tall,
   }
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_precision_loss,
   clippy::cast_sign_loss,
   reason = "both sides are at most 1920"
)]
fn level([wide, tall]: [f32; 2], area: [u32; 2], zoom: f32) -> [u32; 2] {
   let needed = (area[0] as f32 / wide).max(area[1] as f32 / tall) * zoom;
   let share = [0.25, 0.5].into_iter().find(|&share| needed <= share).unwrap_or(1.0);
   [wide, tall].map(|side| ((side * share).round() as u32).max(1))
}

pub fn read(path: &Path) -> Result<DynamicImage, String> {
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

#[expect(clippy::cast_precision_loss, reason = "picture sides stay far below 2^24")]
fn prepare(picture: &Picture, area: Option<[u32; 2]>, source: &mut Option<(PathBuf, DynamicImage)>) -> Result<String, String> {
   let name = cut_name(picture, area)?;
   let folder = crate::image_server::folder();
   let path = folder.join(&name);
   if path.exists() {
      return Ok(name);
   }
   let source = match source {
      Some((file, held)) if *file == picture.file => held,
      _ => &mut source.insert((picture.file.clone(), fitted(read(&picture.file)?, WIDEST, TALLEST))).1,
   };
   let shape = area.map(|[wide, tall]| wide as f32 / tall.max(1) as f32);
   let (left, top, wide, tall) = part(source.width(), source.height(), picture, shape);
   let mut cut = source.crop_imm(left, top, wide, tall);
   let mut blur = picture.blur.clamp(0.0, MOST_BLUR);
   if let Some([most_wide, most_tall]) = area {
      cut = fitted(cut, most_wide, most_tall);
      blur *= cut.width() as f32 / wide as f32;
   }
   let (wide, tall) = (cut.width(), cut.height());
   if blur >= 1.0 {
      let small = cut.resize(
         (wide / SHRINK).max(1),
         (tall / SHRINK).max(1),
         FilterType::Triangle,
      );
      let sigma = blur / SHRINK as f32;
      cut = DynamicImage::ImageRgb8(imageops::fast_blur(&small.to_rgb8(), sigma));
   }
   fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
   fs::write(&path, jpeg(&cut)?).map_err(|err| err.to_string())?;
   Ok(name)
}

fn cut_name(picture: &Picture, area: Option<[u32; 2]>) -> Result<String, String> {
   let changed = fs::metadata(&picture.file)
      .and_then(|meta| meta.modified())
      .map_err(|err| format!("{}: {err}", picture.file.file_name().unwrap_or_default().display()))?
      .duration_since(SystemTime::UNIX_EPOCH)
      .unwrap_or_default();
   let look = format!(
      "{} {} {:.0} {:.2} {:.2} {:.2} {:?}",
      picture.file.display(),
      changed.as_nanos(),
      picture.blur,
      picture.zoom,
      picture.across,
      picture.down,
      area.unwrap_or_default()
   );
   Ok(format!("{PREFIX}{:08x}.jpg", crc32fast::hash(look.as_bytes())))
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_precision_loss,
   clippy::cast_sign_loss,
   reason = "picture sides stay far below 2^24 and every factor is clamped to 0..=1"
)]
fn part(wide: u32, tall: u32, picture: &Picture, shape: Option<f32>) -> (u32, u32, u32, u32) {
   let zoom = if picture.zoom.is_finite() {
      picture.zoom.clamp(1.0, MOST_ZOOM)
   } else {
      1.0
   };
   let side = |full: u32| ((full as f32 / zoom) as u32).clamp(1, full);
   let (mut cut_wide, mut cut_tall) = (side(wide), side(tall));
   if let Some(shape) = shape.filter(|shape| shape.is_finite() && *shape > 0.0) {
      cut_wide = cut_wide.min((cut_tall as f32 * shape) as u32).max(1);
      cut_tall = cut_tall.min((cut_wide as f32 / shape) as u32).max(1);
   }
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

fn forget_others(folder: &Path, keep: &[String]) {
   let Ok(files) = fs::read_dir(folder) else {
      return;
   };
   for file in files.flatten().map(|file| file.path()) {
      let kept = file
         .file_name()
         .is_some_and(|name| keep.iter().any(|keep| name == keep.as_str()));
      if !kept && is_background(&file)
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
      assert_eq!(part(1000, 500, &picture(1.0, 1.0, 1.0), None), (0, 0, 1000, 500));
      assert_eq!(part(1000, 500, &picture(2.0, 0.5, 1.0), None), (250, 250, 500, 250));
      assert_eq!(part(1000, 500, &picture(f32::NAN, 9.0, -1.0), None), (0, 0, 1000, 500));
      assert_eq!(part(1, 1, &picture(4.0, 1.0, 1.0), None), (0, 0, 1, 1));
   }

   #[test]
   fn the_cut_takes_the_shape_of_the_area() {
      assert_eq!(part(1000, 500, &picture(1.0, 0.5, 0.0), Some(0.5)), (375, 0, 250, 500));
      assert_eq!(part(1000, 500, &picture(1.0, 0.0, 1.0), Some(10.0)), (0, 400, 1000, 100));
      assert_eq!(part(1000, 500, &picture(2.0, 1.0, 1.0), Some(1.0)), (750, 250, 250, 250));
      assert_eq!(part(1, 1, &picture(1.0, 0.0, 0.0), Some(50.0)), (0, 0, 1, 1));
   }

   #[test]
   fn zoom_and_position_only_move_the_picture() {
      let shown = |zoom, across, down| {
         Shown {
            url:      "".into(),
            strength: 1.0,
            spot:     Some(spot(&picture(zoom, across, down), [1000.0, 500.0])),
         }
      };
      assert_eq!(shown(1.0, 0.5, 0.0).place([250.0, 500.0]), Some([-375.0, 0.0, 1000.0, 500.0]));
      assert_eq!(shown(1.0, 0.0, 1.0).place([1000.0, 100.0]), Some([0.0, -400.0, 1000.0, 500.0]));
      assert_eq!(shown(2.0, 1.0, 1.0).place([500.0, 250.0]), Some([-500.0, -250.0, 1000.0, 500.0]));
      assert_eq!(shown(1.0, 0.2, 0.2).window_place(), None);
      assert_eq!(shown(2.0, 1.0, 0.0).window_place(), Some([-1.0, 0.0, 2.0, 2.0]));
   }

   #[test]
   fn a_copy_is_a_quarter_a_half_or_the_whole_picture() {
      for (area, zoom, copy) in [
         ([200, 100], 1.0, [200, 150]),
         ([100, 151], 1.0, [400, 300]),
         ([200, 150], 2.0, [400, 300]),
         ([200, 150], 2.1, [800, 600]),
         ([4000, 10], 1.0, [800, 600]),
      ] {
         assert_eq!(level([800.0, 600.0], area, zoom), copy, "{area:?} x{zoom}");
      }
      assert_eq!(level([1.0, 9.0], [0, 0], 1.0), [1, 2]);
   }

   #[test]
   fn a_small_change_of_the_window_keeps_the_picture() {
      assert!(still_fits([384, 960], [384, 1056]));
      assert!(still_fits([384, 960], [320, 832]));
      assert!(!still_fits([384, 960], [384, 480]));
      assert!(!still_fits([384, 960], [576, 1440]));
      assert!(!still_fits([960, 960], [320, 320]));
   }

   #[test]
   fn an_area_gets_no_more_pixels_than_it_shows() {
      assert_eq!(area(299.0, 761.0), [384, 960]);
      assert_eq!(area(5000.0, 5000.0), [WIDEST, TALLEST]);
      assert_eq!(area(0.0, f32::NAN)[0], 32);
   }

   #[test]
   fn big_pictures_shrink_and_small_ones_stay() {
      let big = fitted(DynamicImage::new_rgb8(5000, 1000), WIDEST, TALLEST);
      assert_eq!((big.width(), big.height()), (1920, 384));
      let small = fitted(DynamicImage::new_rgb8(80, 60), WIDEST, TALLEST);
      assert_eq!((small.width(), small.height()), (80, 60));
   }
}
