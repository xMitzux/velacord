mod beside;
mod com;
mod ends;
mod painter;
mod surface;
mod wallpaper;

use std::{
   array,
   cell::{
      Cell,
      RefCell,
   },
   ffi::c_void,
   mem,
   path::PathBuf,
   ptr::{
      NonNull,
      null_mut,
      with_exposed_provenance_mut,
   },
   slice,
   sync::{
      Once,
      atomic::{
         AtomicBool,
         AtomicPtr,
         Ordering,
      },
   },
};

use phoenix_hook::{
   Inline,
   image::{
      Image,
      WORD,
   },
};
use windows_sys::{
   Win32::{
      Foundation::{
         HWND,
         POINT,
         RECT,
      },
      Graphics::Gdi::{
         ClientToScreen,
         GetMonitorInfoW,
         MONITOR_DEFAULTTONEAREST,
         MONITORINFO,
         MonitorFromWindow,
      },
      System::{
         LibraryLoader::GetModuleHandleW,
         Threading::{
            GetCurrentProcessId,
            GetCurrentThreadId,
         },
      },
      UI::{
         Accessibility::{
            HWINEVENTHOOK,
            SetWinEventHook,
         },
         WindowsAndMessaging::{
            EVENT_OBJECT_LOCATIONCHANGE,
            GetClientRect,
            IsWindow,
            OBJID_WINDOW,
            WINEVENT_OUTOFCONTEXT,
         },
      },
   },
   core::{
      GUID,
      w,
   },
};

pub use self::{
   beside::{
      is_now as is_beside,
      look as look_beside,
   },
   painter::Look,
};
use self::{
   com::{
      Com,
      ask,
   },
   ends::Cut,
   painter::{
      Page,
      Painter,
      Pixels,
   },
   wallpaper::Wish,
};
use super::{
   Above,
   Laid,
   Pane,
};
use crate::{
   accessories,
   detour::guarded,
   host::peek,
   os,
};

const DEVICE: GUID = GUID::from_u128(0xdb6f6ddb_ac77_4e88_8253_819df9bbf140);
const CONTEXT_OF_DEVICE: usize = 40;
const CONTEXT: GUID = GUID::from_u128(0xbb2c6faa_b5fb_4082_8e6b_388b8cfa90e1);
const FILL: usize = 132;
const KIND_OF_CONTEXT: usize = 112;
const AT_ONCE: u32 = 0;
const RENDERER_WORDS: usize = 384;
const WORDS_AT_ONCE: usize = 16;
const PE_START: usize = 0x3C;
const IMAGE_SIZE: usize = 0x50;

const FILLS: usize = 12;
const HEAD: usize = 3;

type FillCall =
   unsafe extern "system" fn(*mut c_void, *mut c_void, *const [f32; 4], *const [i32; 4], u32);

static FILLED: [AtomicPtr<c_void>; FILLS] = [const { AtomicPtr::new(null_mut()) }; FILLS];
static HOOKED: AtomicBool = AtomicBool::new(false);
static PAINTS: AtomicBool = AtomicBool::new(false);
static BROKEN: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, PartialEq)]
struct Sheet {
   corner:  [i32; 2],
   size:    [u32; 2],
   picture: u64,
   look:    Look,
   panes:   Vec<Pane>,
}

impl Sheet {
   fn looks_like(&self, other: &Self) -> bool {
      let still = |sheet: &Self| {
         let mut still = sheet.clone();
         still
            .panes
            .iter_mut()
            .for_each(|pane| pane.start = [0.0; 2]);
         still
      };
      still(self) == still(other)
   }
}

struct Seen {
   renderer: usize,
   window:   usize,
   sheet:    Option<Sheet>,
   above:    Above,
}

struct Frame {
   renderer: usize,
   look:     Look,
   picture:  Option<PathBuf>,
   sheet:    Option<Layer>,
}

#[derive(Clone)]
struct Layer {
   window: usize,
   sheet:  Sheet,
   above:  Above,
}

struct Open {
   context: Com,
   view:    Com,
   layer:   Layer,
   parts:   Vec<Cut>,
}

thread_local! {
   static NEXT: RefCell<Option<Frame>> = const { RefCell::new(None) };
   static PAINTER: RefCell<Option<Painter>> = const { RefCell::new(None) };
   static KNOWN: RefCell<Vec<Seen>> = const { RefCell::new(Vec::new()) };
   static FOLLOWS: Cell<bool> = const { Cell::new(false) };
   static STALE: Cell<bool> = const { Cell::new(false) };
   static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
}

pub fn paints() -> bool {
   PAINTS.load(Ordering::Acquire)
}

pub fn is_possible() -> bool {
   !BROKEN.load(Ordering::Acquire)
}

pub fn leave() {
   PAINTS.store(false, Ordering::Release);
   wallpaper::forget();
}

fn give_up(why: &str) {
   if !BROKEN.swap(true, Ordering::AcqRel) {
      log::warn!("glass: no lens on this computer, {why}");
   }
   PAINTS.store(false, Ordering::Release);
   accessories::redraw_all_windows();
}

fn words_of(renderer: usize) -> Vec<usize> {
   (0..RENDERER_WORDS / WORDS_AT_ONCE)
      .map_while(|at| peek::<WORDS_AT_ONCE>(renderer + at * WORDS_AT_ONCE * size_of::<usize>()))
      .flatten()
      .collect()
}

fn library() -> Option<[usize; 2]> {
   let start = unsafe { GetModuleHandleW(w!("d3d11.dll")) }.expose_provenance();
   if start == 0 {
      return None;
   }
   let [header] = peek::<1>(start + PE_START)?;
   let [size] = peek::<1>(start + (header & 0xFFFF_FFFF) + IMAGE_SIZE)?;
   Some([start, start + (size & 0xFFFF_FFFF)])
}

fn device_in(words: &[usize]) -> Option<Com> {
   let [start, end] = library()?;
   words
      .iter()
      .copied()
      .filter(|word| *word != 0 && word.is_multiple_of(align_of::<usize>()))
      .filter(|word| peek::<1>(*word).is_some_and(|[table]| (start..end).contains(&table)))
      .find_map(|word| unsafe { Com::held(with_exposed_provenance_mut(word)) }?.cast(&DEVICE))
}

fn context_of(device: &Com) -> Option<Com> {
   let context = Com::made(|out| {
      unsafe { ask!(device, CONTEXT_OF_DEVICE, out => *mut *mut c_void; ()) };
      0
   })
   .ok()?;
   let kind = unsafe { ask!(&context, KIND_OF_CONTEXT; u32) };
   context.cast(&CONTEXT).filter(|_| kind == AT_ONCE)
}

fn follow(renderer: usize) {
   static LOOKED: Once = Once::new();
   LOOKED.call_once(|| {
      match hook(renderer) {
         Ok(()) => {
            log::info!("glass: painting under every frame");
            HOOKED.store(true, Ordering::Release);
         },
         Err(why) => give_up(&why),
      }
   });
}

fn hook(renderer: usize) -> Result<(), String> {
   let device = device_in(&words_of(renderer)).ok_or("the graphics device was not found")?;
   let context = context_of(&device).ok_or("the graphics context was not found")?;
   surface::watch(&device)?;
   let detours: [FillCall; FILLS] = [
      filled::<0>,
      filled::<1>,
      filled::<2>,
      filled::<3>,
      filled::<4>,
      filled::<5>,
      filled::<6>,
      filled::<7>,
      filled::<8>,
      filled::<9>,
      filled::<10>,
      filled::<11>,
   ];
   let ways = ways_to_fill(&context);
   if ways.len() > FILLS {
      return Err(format!("windows are filled in {} ways", ways.len()));
   }
   log::info!("glass: windows are filled in {} ways", ways.len());
   for ((way, detour), original) in ways.into_iter().zip(detours).zip(&FILLED) {
      let way = NonNull::new(with_exposed_provenance_mut(way));
      let detour = NonNull::new(detour as *mut c_void);
      let (Some(way), Some(detour)) = (way, detour) else {
         return Err("the graphics context fills nothing".to_owned());
      };
      unsafe { Inline::attach_within(way, detour, original) }.map_err(|err| err.to_string())?;
   }
   Ok(())
}

fn ways_to_fill(context: &Com) -> Vec<usize> {
   let head: [usize; HEAD] = array::from_fn(|call| context.method(call).addr());
   let mut ways = vec![context.method(FILL).expose_provenance()];
   let images = unsafe { Image::loaded() };
   let Some(library) = images.iter().find(|image| image.is_made_of_code(ways[0])) else {
      return ways;
   };
   let fixed = library
      .segments
      .iter()
      .filter(|part| !part.holds_code && !part.writable);
   for part in fixed {
      let words: Vec<_> = part
         .bytes
         .as_chunks::<WORD>()
         .0
         .iter()
         .map(|word| usize::from_le_bytes(*word))
         .collect();
      for way in tables(&words, head).filter(|way| library.is_made_of_code(*way)) {
         if !ways.contains(&way) {
            ways.push(way);
         }
      }
   }
   ways
}

fn tables(words: &[usize], head: [usize; HEAD]) -> impl Iterator<Item = usize> {
   words
      .windows(HEAD)
      .enumerate()
      .filter(move |(_, start)| **start == head)
      .filter_map(move |(at, _)| words.get(at + FILL).copied())
}

fn size_of_window(window: HWND) -> [u32; 2] {
   let mut inside = RECT::default();
   unsafe { GetClientRect(window, &raw mut inside) };
   [inside.right, inside.bottom].map(|side| u32::try_from(side).unwrap_or(0))
}

fn is_alive(window: usize) -> bool {
   unsafe { IsWindow(with_exposed_provenance_mut(window)) != 0 }
}

fn window_of(renderer: usize, size: [u32; 2]) -> Option<usize> {
   KNOWN.with_borrow_mut(|known| {
      known.retain(|seen| is_alive(seen.window));
      let held = known.iter_mut().find(|seen| seen.renderer == renderer);
      let fits = |window: usize| size_of_window(with_exposed_provenance_mut(window)) == size;
      if let Some(seen) = held.as_ref().filter(|seen| fits(seen.window)) {
         return Some(seen.window);
      }
      let mut pages = Vec::new();
      os::each_window(|window| {
         if super::windows::is_page(window) {
            pages.push(window.expose_provenance());
         }
      });
      let fitting = pages.iter().copied().find(|window| fits(*window));
      if let Some(seen) = held {
         seen.window = fitting.unwrap_or(seen.window);
         return Some(seen.window);
      }
      let window = fitting.or_else(|| pages.first().copied())?;
      known.push(Seen {
         renderer,
         window,
         sheet: None,
         above: Above::default(),
      });
      Some(window)
   })
}

fn screen_of(window: HWND) -> Option<[i32; 4]> {
   let mut about = MONITORINFO {
      cbSize: u32::try_from(size_of::<MONITORINFO>()).ok()?,
      ..unsafe { mem::zeroed() }
   };
   let is_known = unsafe {
      GetMonitorInfoW(
         MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
         &raw mut about,
      ) != 0
   };
   let RECT {
      left,
      top,
      right,
      bottom,
   } = about.rcMonitor;
   is_known.then_some([left, top, right - left, bottom - top])
}

fn corner_of(window: HWND) -> [i32; 2] {
   let mut corner = POINT { x: 0, y: 0 };
   unsafe { ClientToScreen(window, &raw mut corner) };
   [corner.x, corner.y]
}

pub fn begin(renderer: usize, look: Look, picture: Option<PathBuf>) {
   if BROKEN.load(Ordering::Acquire) {
      return;
   }
   follow(renderer);
   if !HOOKED.load(Ordering::Acquire) {
      return;
   }
   keep_in_place();
   NEXT.set(Some(Frame {
      renderer,
      look,
      picture,
      sheet: None,
   }));
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "window sides are small numbers"
)]
pub fn lay(Laid { panes, above }: Laid, scale: f32, size: [f32; 2]) -> Option<()> {
   NEXT.with_borrow_mut(|next| {
      let frame = next.as_mut()?;
      let size = size.map(|side| side.round().max(1.0) as u32);
      let window = window_of(frame.renderer, size)?;
      let handle = with_exposed_provenance_mut(window);
      if let Some(screen) = screen_of(handle).filter(|_| !frame.look.is_clear) {
         wallpaper::wish(&Wish {
            picture: frame.picture.clone(),
            screen,
         });
      }
      frame.look.scale = scale;
      let sheet = Sheet {
         corner: if frame.look.is_clear {
            [0; 2]
         } else {
            corner_of(handle)
         },
         size,
         picture: wallpaper::with(|wall| wall.stamp).unwrap_or(0),
         look: frame.look,
         panes,
      };
      KNOWN.with_borrow_mut(|known| {
         let at = known
            .iter()
            .position(|seen| seen.renderer == frame.renderer)?;
         known[at..].rotate_left(1);
         let seen = known.last_mut()?;
         let same = seen
            .sheet
            .as_ref()
            .is_some_and(|before| before.looks_like(&sheet));
         if !same {
            STALE.set(true);
         }
         seen.sheet = Some(sheet.clone());
         seen.above.clone_from(&above);
         Some(())
      })?;
      frame.sheet = Some(Layer {
         window,
         sheet,
         above,
      });
      Some(())
   })
}

pub fn end() {
   NEXT.set(None);
   beside::over();
}

pub fn take_stale() -> bool {
   STALE.replace(false)
}

fn keep_in_place() {
   if FOLLOWS.replace(true) {
      return;
   }
   let hook = unsafe {
      SetWinEventHook(
         EVENT_OBJECT_LOCATIONCHANGE,
         EVENT_OBJECT_LOCATIONCHANGE,
         null_mut(),
         Some(moved),
         GetCurrentProcessId(),
         GetCurrentThreadId(),
         WINEVENT_OUTOFCONTEXT,
      )
   };
   if hook.is_null() {
      log::warn!("glass: the wallpaper only follows the window when Discord draws again");
   }
}

unsafe extern "system" fn moved(
   _: HWINEVENTHOOK,
   _: u32,
   window: HWND,
   object: i32,
   _: i32,
   _: u32,
   _: u32,
) {
   if object != OBJID_WINDOW || !paints() {
      return;
   }
   let is_elsewhere = KNOWN
      .try_with(|known| {
         known.try_borrow().is_ok_and(|known| {
            known
               .iter()
               .filter(|seen| seen.window == window.addr())
               .filter_map(|seen| seen.sheet.as_ref())
               .any(|sheet| !sheet.look.is_clear && sheet.corner != corner_of(window))
         })
      })
      .unwrap_or(false);
   if is_elsewhere {
      crate::modal::force_redraw();
   }
}

fn sheet_now() -> Option<Layer> {
   let own = NEXT
      .try_with(|next| next.try_borrow().ok()?.as_ref()?.sheet.clone())
      .ok()
      .flatten();
   own.or_else(|| {
      let last = KNOWN.try_with(|known| {
         let known = known.try_borrow().ok()?;
         let seen = known.last()?;
         Some(Layer {
            window: seen.window,
            sheet:  seen.sheet.clone()?,
            above:  seen.above.clone(),
         })
      });
      last.ok().flatten().filter(|_| paints())
   })
}

unsafe extern "system" fn filled<const AT: usize>(
   context: *mut c_void,
   view: *mut c_void,
   color: *const [f32; 4],
   rects: *const [i32; 4],
   count: u32,
) {
   let original: FillCall = crate::detour::function_in(&FILLED[AT]);
   unsafe { original(context, view, color, rects, count) };
   if is_beside() {
      return;
   }
   let Some([.., strength]) = unsafe { color.as_ref() }.filter(|_| !rects.is_null()) else {
      return;
   };
   let rects = unsafe { slice::from_raw_parts(rects, count as usize) };
   let Some(layer) = sheet_now().filter(|layer| layer.sheet.look.is_clear || *strength >= 1.0)
   else {
      return;
   };
   let done = guarded(|| unsafe { paint(context, view, &layer, rects) })
      .unwrap_or_else(|| Err("painting stopped".to_owned()));
   match done {
      Ok(true) => {
         if !PAINTS.swap(true, Ordering::AcqRel) {
            accessories::redraw_all_windows();
         }
      },
      Err(err) => give_up(&err),
      Ok(false) => {},
   }
}

unsafe fn paint(
   context: *mut c_void,
   view: *mut c_void,
   layer: &Layer,
   rects: &[[i32; 4]],
) -> Result<bool, String> {
   let sheet = &layer.sheet;
   let (context, view) = unsafe { (Com::held(context), Com::held(view)) };
   let (Some(context), Some(view)) = (context, view) else {
      return Ok(false);
   };
   let Some(texture) = painter::plain_texture(&view) else {
      return Ok(false);
   };
   let of_window = sheet.look.is_clear.then(|| surface::identity(&texture));
   let places: Vec<_> = rects
      .iter()
      .filter_map(|rect| Some((*rect, surface::place_in_window(of_window, *rect)?)))
      .collect();
   if places.is_empty() {
      return Ok(false);
   }
   let device = painter::device_of(&context).ok_or("the context has no device")?;
   PAINTER.with_borrow_mut(|held| {
      if held.as_ref().is_none_or(|painter| !painter.is_for(&device)) {
         *held = None;
         *held = Some(Painter::new(device)?);
      }
      let Some(painter) = held else {
         return Err("no painter".to_owned());
      };
      painter.keep_windows(is_alive);
      let mut is_lost = false;
      let mut show = |wall: &mut wallpaper::Wall| {
         if !painter.knows(wall.stamp) {
            let bytes = mem::take(&mut wall.bytes);
            is_lost = bytes.is_empty();
            if !is_lost {
               painter.take_picture(&context, &Pixels {
                  stamp: wall.stamp,
                  size:  wall.size,
                  bytes: &bytes,
               })?;
            }
         }
         Ok::<_, String>((wall.place, wall.size))
      };
      let screen = if sheet.look.is_clear {
         None
      } else {
         wallpaper::with(&mut show).transpose()?
      };
      if is_lost {
         wallpaper::again();
      }
      let place = |inside: [f32; 2]| {
         match screen {
            Some((Some(screen), _)) => on_window(screen, sheet.corner),
            Some((None, size)) => covering(size, inside),
            None => [0.0, 0.0, inside[0], inside[1]],
         }
      };
      painter.over(&context, &texture, &layer.page(), place, &places)
   })?;
   OPEN.with_borrow_mut(|open| {
      open.retain(|other| other.view.raw() != view.raw() || other.layer.window == layer.window);
      open.push(Open {
         context,
         view,
         layer: layer.clone(),
         parts: places,
      });
   });
   Ok(true)
}

impl Layer {
   fn page(&self) -> Page<'_> {
      Page {
         window: self.window,
         size:   self.sheet.size,
         look:   &self.sheet.look,
         panes:  &self.sheet.panes,
      }
   }
}

fn finish() {
   let open = OPEN
      .try_with(|open| open.try_borrow_mut().map(|mut open| mem::take(&mut *open)))
      .ok()
      .and_then(Result::ok)
      .unwrap_or_default();
   if open.is_empty() {
      return;
   }
   let done = guarded(|| {
      PAINTER.with_borrow(|painter| {
         let Some(painter) = painter else {
            return Ok(());
         };
         open.iter().try_for_each(|open| {
            painter.soften(
               &open.context,
               &open.view,
               &open.layer.page(),
               &open.layer.above,
               &open.parts,
            )
         })
      })
   })
   .unwrap_or_else(|| Err("softening stopped".to_owned()));
   if let Err(err) = done {
      give_up(&err);
   }
}

#[expect(
   clippy::cast_precision_loss,
   reason = "places on a desktop are small numbers"
)]
fn on_window([left, top, wide, tall]: [i32; 4], [x, y]: [i32; 2]) -> [f32; 4] {
   [left - x, top - y, wide, tall].map(|side| side as f32)
}

#[expect(
   clippy::cast_precision_loss,
   reason = "sides of a picture are small numbers"
)]
fn covering(size: [u32; 2], [wide, tall]: [f32; 2]) -> [f32; 4] {
   let [picture_wide, picture_tall] = size.map(|side| side.max(1) as f32);
   let share = (wide / picture_wide).max(tall / picture_tall);
   let grown = [picture_wide * share, picture_tall * share];
   [
      (wide - grown[0]) / 2.0,
      (tall - grown[1]) / 2.0,
      grown[0],
      grown[1],
   ]
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_wallpaper_stays_where_the_desktop_shows_it() {
      assert_eq!(on_window([0, 0, 1920, 1080], [83, 41]), [
         -83.0, -41.0, 1920.0, 1080.0
      ]);
      assert_eq!(on_window([0, -1080, 1920, 1080], [100, -900]), [
         -100.0, -180.0, 1920.0, 1080.0
      ]);
   }

   #[test]
   fn scrolling_a_list_leaves_the_glass_as_it_is() {
      let pane = Pane {
         place: [84.0, 40.0, 267.0, 720.0],
         start: [98.0, 4.0],
         ..Pane::default()
      };
      let sheet = |pane| {
         Sheet {
            corner:  [0, 0],
            size:    [640, 480],
            picture: 1,
            look:    Look::default(),
            panes:   vec![pane],
         }
      };
      let scrolled = Pane {
         start: [98.0, 10.0],
         ..pane
      };
      let wider = Pane { round: 8.0, ..pane };
      assert!(sheet(pane).looks_like(&sheet(scrolled)));
      assert!(!sheet(pane).looks_like(&sheet(wider)));
   }

   #[test]
   fn every_table_of_the_graphics_library_is_found() {
      let mut words = vec![0; 3 * FILL];
      words[5..8].copy_from_slice(&[1, 2, 3]);
      words[5 + FILL] = 70;
      words[200..203].copy_from_slice(&[1, 2, 4]);
      words[200 + FILL] = 71;
      words[240..243].copy_from_slice(&[1, 2, 3]);
      words[240 + FILL] = 72;
      words[390..393].copy_from_slice(&[1, 2, 3]);
      assert_eq!(tables(&words, [1, 2, 3]).collect::<Vec<_>>(), [70, 72]);
   }

   #[test]
   fn an_own_picture_covers_the_window() {
      assert_eq!(covering([1000, 1000], [1600.0, 900.0]), [
         0.0, -350.0, 1600.0, 1600.0
      ]);
      assert_eq!(covering([4000, 1000], [1600.0, 900.0]), [
         -1000.0, 0.0, 3600.0, 900.0
      ]);
   }
}
