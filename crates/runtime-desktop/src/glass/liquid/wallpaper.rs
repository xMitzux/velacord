use std::{
   env,
   ffi::OsString,
   fs,
   mem,
   os::windows::ffi::OsStringExt as _,
   path::{
      Path,
      PathBuf,
   },
   ptr::null_mut,
   sync::Mutex,
   time::{
      Duration,
      Instant,
      SystemTime,
   },
};

use image::{
   DynamicImage,
   Rgba,
   RgbaImage,
   imageops::{
      self,
      FilterType,
   },
};
use windows_sys::{
   Win32::{
      Foundation::RECT,
      System::Com::{
         CLSCTX_ALL,
         COINIT_MULTITHREADED,
         CoCreateInstance,
         CoInitializeEx,
         CoTaskMemFree,
         CoUninitialize,
      },
   },
   core::{
      GUID,
      HRESULT,
      PWSTR,
   },
};

use super::com::{
   Com,
   ask,
};
use crate::{
   accessories,
   picture,
   soon::Soon,
   switches::locked,
};

const DESK: GUID = GUID::from_u128(0xc2cf3110_460e_4fc1_b9d0_8a1c0c9cc4bd);
const ABOUT_DESK: GUID = GUID::from_u128(0xb92b56a9_8b55_4e14_9a89_0199bbb6f93b);
const PICTURE_ON: usize = 4;
const SCREEN_NAME: usize = 5;
const SCREEN_COUNT: usize = 6;
const SCREEN_PLACE: usize = 7;
const COLOR: usize = 9;
const WAY: usize = 11;

const WIDEST: u32 = 2560;
const LOOK_AGAIN: Duration = Duration::from_secs(4);
const LONGEST_PATH: usize = 32_768;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Way {
   Middle,
   Repeated,
   Stretched,
   Inside,
   #[default]
   Filled,
   Across,
}

impl Way {
   const fn of(number: i32) -> Self {
      match number {
         0 => Self::Middle,
         1 => Self::Repeated,
         2 => Self::Stretched,
         3 => Self::Inside,
         5 => Self::Across,
         _ => Self::Filled,
      }
   }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wish {
   pub picture: Option<PathBuf>,
   pub screen:  [i32; 4],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Found {
   picture: Option<PathBuf>,
   changed: Option<SystemTime>,
   way:     Way,
   color:   [u8; 3],
   desk:    [i32; 4],
}

pub struct Wall {
   pub stamp: u64,
   pub place: Option<[i32; 4]>,
   pub size:  [u32; 2],
   pub bytes: Vec<u8>,
}

#[derive(Default)]
struct Held {
   wish:   Option<Wish>,
   looked: Option<Instant>,
   made:   Option<(Wish, Found)>,
   wall:   Option<Wall>,
   stamp:  u64,
}

static HELD: Mutex<Held> = Mutex::new(Held {
   wish:   None,
   looked: None,
   made:   None,
   wall:   None,
   stamp:  0,
});
static LOOK: Soon = Soon::new("velacord-wallpaper", look);

pub fn wish(wish: &Wish) {
   let mut held = locked(&HELD);
   let is_new = held.wish.as_ref() != Some(wish);
   if !is_new && held.looked.is_some_and(|at| at.elapsed() < LOOK_AGAIN) {
      return;
   }
   held.looked = Some(Instant::now());
   if is_new {
      held.wish = Some(wish.clone());
   }
   drop(held);
   LOOK.ask();
}

pub fn forget() {
   let mut held = locked(&HELD);
   let stamp = held.stamp;
   *held = Held {
      stamp,
      ..Held::default()
   };
}

pub fn with<T>(see: impl FnOnce(&mut Wall) -> T) -> Option<T> {
   locked(&HELD).wall.as_mut().map(see)
}

pub fn again() {
   let mut held = locked(&HELD);
   held.made = None;
   held.looked = None;
}

fn look() {
   let Some(wish) = locked(&HELD).wish.clone() else {
      return;
   };
   let found = wish.picture.as_ref().map_or_else(
      || on_desk(wish.screen),
      |picture| {
         Found {
            picture: Some(picture.clone()),
            ..Found::default()
         }
      },
   );
   let found = Found {
      changed: found
         .picture
         .as_ref()
         .and_then(|path| fs::metadata(path).ok()?.modified().ok()),
      ..found
   };
   let made = (wish, found);
   if locked(&HELD).made.as_ref() == Some(&made) {
      return;
   }
   let (wish, found) = &made;
   let own = wish.picture.is_some();
   let picture = found.picture.as_deref().and_then(opened);
   let image = if own {
      picture.map(|picture| shrunk(&picture))
   } else {
      Some(on_screen(picture.as_ref(), wish.screen, found))
   };
   let mut held = locked(&HELD);
   held.stamp += 1;
   let stamp = held.stamp;
   held.wall = image.map(|image| {
      Wall {
         stamp,
         place: (!own).then_some(wish.screen),
         size: [image.width(), image.height()],
         bytes: image.into_raw(),
      }
   });
   held.made = Some(made);
   drop(held);
   accessories::redraw_all_windows();
}

fn copy_of_windows() -> Option<PathBuf> {
   let folder = PathBuf::from(env::var_os("APPDATA")?);
   let copy = folder.join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
   copy.is_file().then_some(copy)
}

fn opened(path: &Path) -> Option<DynamicImage> {
   picture::read(path)
      .or_else(|err| {
         log::info!("glass: the wallpaper can't be read: {err}, trying the copy of Windows");
         copy_of_windows()
            .ok_or_else(|| "there is no copy".to_owned())
            .and_then(|copy| picture::read(&copy))
      })
      .inspect_err(|err| log::warn!("glass: no wallpaper: {err}"))
      .ok()
}

fn shrunk(picture: &DynamicImage) -> RgbaImage {
   if picture.width() <= WIDEST && picture.height() <= WIDEST {
      picture.to_rgba8()
   } else {
      picture
         .resize(WIDEST, WIDEST, FilterType::Triangle)
         .to_rgba8()
   }
}

fn lay(way: Way, [wide, tall]: [f64; 2], screen: [f64; 4], desk: [f64; 4]) -> [f64; 4] {
   let [left, top, room_wide, room_tall] = if way == Way::Across {
      [desk[0] - screen[0], desk[1] - screen[1], desk[2], desk[3]]
   } else {
      [0.0, 0.0, screen[2], screen[3]]
   };
   let grown = match way {
      Way::Middle | Way::Repeated => [wide, tall],
      Way::Stretched => [room_wide, room_tall],
      Way::Inside => {
         let share = (room_wide / wide).min(room_tall / tall);
         [wide * share, tall * share]
      },
      Way::Filled | Way::Across => {
         let share = (room_wide / wide).max(room_tall / tall);
         [wide * share, tall * share]
      },
   };
   [
      left + (room_wide - grown[0]) / 2.0,
      top + (room_tall - grown[1]) / 2.0,
      grown[0],
      grown[1],
   ]
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "the sides are rounded, positive and at most as big as the screen"
)]
const fn whole(side: f64) -> u32 {
   side.round().max(1.0) as u32
}

fn piece(picture: &DynamicImage, place: [f64; 4], room: [u32; 2]) -> Option<([u32; 2], RgbaImage)> {
   let sides = [picture.width(), picture.height()].map(f64::from);
   let cut = [0, 1].map(|way| {
      let from = place[way].max(0.0);
      let to = (place[way] + place[way + 2]).min(f64::from(room[way]));
      let share = sides[way] / place[way + 2];
      (from, to, (from - place[way]) * share, (to - from) * share)
   });
   if cut.iter().any(|(from, to, ..)| to - from < 1.0) {
      return None;
   }
   let [(left, right, x, wide), (top, bottom, y, tall)] = cut;
   let [x, y] = [x, y].map(|side| whole(side + 1.0) - 1);
   let part = picture.crop_imm(x, y, whole(wide), whole(tall));
   let [wide, tall] = [whole(right - left), whole(bottom - top)];
   let part = if [part.width(), part.height()] == [wide, tall] {
      part
   } else {
      part.resize_exact(wide, tall, FilterType::Triangle)
   };
   Some((
      [whole(left + 1.0) - 1, whole(top + 1.0) - 1],
      part.to_rgba8(),
   ))
}

fn on_screen(picture: Option<&DynamicImage>, screen: [i32; 4], found: &Found) -> RgbaImage {
   let [_, _, wide, tall] = screen.map(f64::from);
   let share = (f64::from(WIDEST) / wide.max(1.0)).min(1.0);
   let room = [whole(wide * share), whole(tall * share)];
   let [red, green, blue] = found.color;
   let mut canvas = RgbaImage::from_pixel(room[0], room[1], Rgba([red, green, blue, 255]));
   let Some(picture) = picture else {
      return canvas;
   };
   let sides = [picture.width(), picture.height()].map(f64::from);
   let place = lay(
      found.way,
      sides,
      screen.map(f64::from),
      found.desk.map(f64::from),
   )
   .map(|side| side * share);
   if found.way == Way::Repeated {
      let tile = [place[2].max(1.0), place[3].max(1.0)];
      let mut top = 0.0;
      while top < f64::from(room[1]) {
         let mut left = 0.0;
         while left < f64::from(room[0]) {
            if let Some((at, part)) = piece(picture, [left, top, tile[0], tile[1]], room) {
               imageops::replace(&mut canvas, &part, at[0].into(), at[1].into());
            }
            left += tile[0];
         }
         top += tile[1];
      }
      return canvas;
   }
   if let Some((at, part)) = piece(picture, place, room) {
      if at == [0, 0] && [part.width(), part.height()] == room {
         return part;
      }
      imageops::overlay(&mut canvas, &part, at[0].into(), at[1].into());
   }
   canvas
}

struct Visit;

impl Visit {
   fn begin() -> Option<Self> {
      let answer = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED.cast_unsigned()) };
      (answer >= 0).then_some(Self)
   }
}

impl Drop for Visit {
   fn drop(&mut self) {
      unsafe { CoUninitialize() };
   }
}

unsafe fn text(raw: PWSTR) -> Option<OsString> {
   if raw.is_null() {
      return None;
   }
   let len = (0..LONGEST_PATH)
      .take_while(|&at| unsafe { *raw.add(at) } != 0)
      .count();
   let text = OsString::from_wide(unsafe { std::slice::from_raw_parts(raw, len) });
   unsafe { CoTaskMemFree(raw.cast()) };
   (!text.is_empty()).then_some(text)
}

struct Screen {
   name:  Vec<u16>,
   place: [i32; 4],
}

fn screens(desk: &Com) -> Vec<Screen> {
   let mut count = 0_u32;
   unsafe { ask!(desk, SCREEN_COUNT, &raw mut count => *mut u32; HRESULT) };
   (0..count.min(16))
      .filter_map(|at| {
         let mut raw: PWSTR = null_mut();
         unsafe { ask!(desk, SCREEN_NAME, at => u32, &raw mut raw => *mut PWSTR; HRESULT) };
         let name = unsafe { text(raw) }?;
         let name: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(name.as_os_str())
            .chain([0])
            .collect();
         let mut place: RECT = unsafe { mem::zeroed() };
         let answer = unsafe {
            ask!(desk, SCREEN_PLACE, name.as_ptr() => *const u16, &raw mut place => *mut RECT; HRESULT)
         };
         (answer == 0).then(|| Screen {
            name,
            place: [
               place.left,
               place.top,
               place.right - place.left,
               place.bottom - place.top,
            ],
         })
      })
      .collect()
}

fn around(screens: &[Screen]) -> Option<[i32; 4]> {
   screens
      .iter()
      .map(|screen| screen.place)
      .reduce(|[x, y, wide, tall], [left, top, w, h]| {
         let [from_x, from_y] = [x.min(left), y.min(top)];
         [
            from_x,
            from_y,
            (x + wide).max(left + w) - from_x,
            (y + tall).max(top + h) - from_y,
         ]
      })
}

fn on_desk(screen: [i32; 4]) -> Found {
   let fallback = || {
      Found {
         picture: copy_of_windows(),
         desk: screen,
         ..Found::default()
      }
   };
   let Some(_visit) = Visit::begin() else {
      return fallback();
   };
   let desk =
      Com::made(|out| unsafe { CoCreateInstance(&DESK, null_mut(), CLSCTX_ALL, &ABOUT_DESK, out) });
   let desk = match desk {
      Ok(desk) => desk,
      Err(code) => {
         log::info!(
            "glass: Windows doesn't tell its wallpaper: {:#010x}",
            code.cast_unsigned()
         );
         return fallback();
      },
   };
   let screens = screens(&desk);
   let name = screens
      .iter()
      .find(|known| known.place == screen)
      .or_else(|| screens.first());
   let picture = name.and_then(|known| {
      let mut raw: PWSTR = null_mut();
      unsafe {
         ask!(&desk, PICTURE_ON, known.name.as_ptr() => *const u16, &raw mut raw => *mut PWSTR; HRESULT);
         text(raw)
      }
   });
   let (mut way, mut color) = (4_i32, 0_u32);
   unsafe {
      ask!(&desk, WAY, &raw mut way => *mut i32; HRESULT);
      ask!(&desk, COLOR, &raw mut color => *mut u32; HRESULT);
   }
   let [red, green, blue, _] = color.to_le_bytes();
   Found {
      picture: picture.map(PathBuf::from),
      changed: None,
      way:     Way::of(way),
      color:   [red, green, blue],
      desk:    around(&screens).unwrap_or(screen),
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const SCREEN: [f64; 4] = [0.0, 0.0, 1920.0, 1080.0];

   #[test]
   fn every_way_lays_the_picture_like_windows() {
      let wide = [4000.0, 1000.0];
      assert_eq!(lay(Way::Filled, wide, SCREEN, SCREEN), [
         -1200.0, 0.0, 4320.0, 1080.0
      ]);
      assert_eq!(lay(Way::Inside, wide, SCREEN, SCREEN), [
         0.0, 300.0, 1920.0, 480.0
      ]);
      assert_eq!(lay(Way::Stretched, wide, SCREEN, SCREEN), SCREEN);
      assert_eq!(lay(Way::Middle, [100.0, 80.0], SCREEN, SCREEN), [
         910.0, 500.0, 100.0, 80.0
      ]);
      let above = [0.0, -1080.0, 1920.0, 1080.0];
      let desk = [0.0, -1080.0, 1920.0, 2160.0];
      assert_eq!(lay(Way::Across, [1920.0, 2160.0], above, desk), [
         0.0, 0.0, 1920.0, 2160.0
      ]);
      assert_eq!(lay(Way::Across, [1920.0, 2160.0], SCREEN, desk), [
         0.0, -1080.0, 1920.0, 2160.0
      ]);
   }

   #[test]
   fn a_small_picture_in_the_middle_has_the_color_of_the_desktop_around_it() {
      let picture = DynamicImage::ImageRgba8(RgbaImage::from_pixel(10, 10, Rgba([200, 0, 0, 255])));
      let found = Found {
         way: Way::Middle,
         color: [1, 2, 3],
         ..Found::default()
      };
      let shown = on_screen(Some(&picture), [0, 0, 100, 60], &found);
      assert_eq!(shown.dimensions(), (100, 60));
      assert_eq!(shown.get_pixel(5, 5).0, [1, 2, 3, 255]);
      assert_eq!(shown.get_pixel(50, 30).0, [200, 0, 0, 255]);
      assert_eq!(shown.get_pixel(44, 30).0, [1, 2, 3, 255]);
   }

   #[test]
   fn a_repeated_picture_covers_everything() {
      let picture = DynamicImage::ImageRgba8(RgbaImage::from_pixel(30, 30, Rgba([9, 9, 9, 255])));
      let found = Found {
         way: Way::Repeated,
         color: [1, 2, 3],
         ..Found::default()
      };
      let shown = on_screen(Some(&picture), [0, 0, 100, 70], &found);
      assert!(shown.pixels().all(|pixel| pixel.0 == [9, 9, 9, 255]));
   }
}
