use std::{
   cell::RefCell,
   ffi::c_void,
   mem,
   ptr::{
      NonNull,
      null_mut,
   },
   sync::atomic::AtomicPtr,
};

use phoenix_hook::Inline;
use windows_sys::{
   Win32::{
      Foundation::{
         POINT,
         RECT,
      },
      System::LibraryLoader::{
         GetModuleHandleW,
         GetProcAddress,
      },
   },
   core::{
      GUID,
      HRESULT,
      s,
      w,
   },
};

use super::com::{
   Com,
   ask,
};

const ANYTHING: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const GRAPHICS: GUID = GUID::from_u128(0x54ec77fa_1377_44e6_8c32_88fd5f44c84c);
const COMPOSER: GUID = GUID::from_u128(0xc37ea93a_e7aa_450d_b16f_9746cb0407f3);
const MAKE_SURFACE: usize = 8;
const MAKE_WIDE_SURFACE: usize = 9;
const BEGIN: usize = 3;
const END: usize = 4;
const COLORS: u32 = 87;
const FEEDS_ALPHA: u32 = 1;
const REMEMBERED: usize = 12;

type Compose = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
type Begin = unsafe extern "system" fn(
   *mut c_void,
   *const RECT,
   *const GUID,
   *mut *mut c_void,
   *mut POINT,
) -> HRESULT;

type End = unsafe extern "system" fn(*mut c_void) -> HRESULT;

static PLAIN: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static WIDE: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static PLAIN_END: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static WIDE_END: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Part {
   sheet: usize,
   at:    [i32; 2],
   from:  [i32; 2],
   size:  [i32; 2],
}

thread_local! {
   static OPENED: RefCell<Vec<Part>> = const { RefCell::new(Vec::new()) };
}

impl Part {
   fn place_of(&self, [left, top, right, bottom]: [i32; 4]) -> Option<[i32; 2]> {
      let [x, y] = self.at;
      let [wide, tall] = self.size;
      let is_within = left >= x
         && top >= y
         && right <= x.saturating_add(wide)
         && bottom <= y.saturating_add(tall);
      is_within.then(|| [self.from[0] + left - x, self.from[1] + top - y])
   }
}

fn remember(opened: &mut Vec<Part>, part: Part) {
   opened.retain(|held| held.at != part.at || held.sheet != part.sheet);
   if opened.len() == REMEMBERED {
      opened.remove(0);
   }
   opened.push(part);
}

pub fn identity(object: &Com) -> usize {
   object
      .cast(&ANYTHING)
      .map_or(0, |object| object.raw().expose_provenance())
}

pub fn place_in_window(sheet: Option<usize>, rect: [i32; 4]) -> Option<[i32; 2]> {
   OPENED.with_borrow(|opened| {
      opened
         .iter()
         .rev()
         .filter(|part| sheet.is_none_or(|sheet| part.sheet == sheet))
         .find_map(|part| part.place_of(rect))
   })
}

unsafe fn began(
   original: &AtomicPtr<c_void>,
   surface: *mut c_void,
   rect: *const RECT,
   kind: *const GUID,
   out: *mut *mut c_void,
   offset: *mut POINT,
) -> HRESULT {
   let original: Begin = crate::detour::function_in(original);
   let answer = unsafe { original(surface, rect, kind, out, offset) };
   if answer >= 0
      && !super::is_beside()
      && let Some(at) = unsafe { offset.as_ref() }
   {
      let sheet = unsafe { out.as_ref().and_then(|sheet| Com::held(*sheet)) }
         .map_or(0, |sheet| identity(&sheet));
      let part = unsafe { rect.as_ref() }.map_or(
         Part {
            sheet,
            at: [at.x, at.y],
            from: [0, 0],
            size: [i32::MAX; 2],
         },
         |rect| {
            Part {
               sheet,
               at: [at.x, at.y],
               from: [rect.left, rect.top],
               size: [rect.right - rect.left, rect.bottom - rect.top],
            }
         },
      );
      let _late = OPENED.try_with(|opened| {
         if let Ok(mut opened) = opened.try_borrow_mut() {
            remember(&mut opened, part);
         }
      });
   }
   answer
}

unsafe extern "system" fn began_plain(
   surface: *mut c_void,
   rect: *const RECT,
   kind: *const GUID,
   out: *mut *mut c_void,
   offset: *mut POINT,
) -> HRESULT {
   unsafe { began(&PLAIN, surface, rect, kind, out, offset) }
}

unsafe extern "system" fn began_wide(
   surface: *mut c_void,
   rect: *const RECT,
   kind: *const GUID,
   out: *mut *mut c_void,
   offset: *mut POINT,
) -> HRESULT {
   unsafe { began(&WIDE, surface, rect, kind, out, offset) }
}

unsafe extern "system" fn ended_plain(surface: *mut c_void) -> HRESULT {
   super::finish();
   let original: End = crate::detour::function_in(&PLAIN_END);
   unsafe { original(surface) }
}

unsafe extern "system" fn ended_wide(surface: *mut c_void) -> HRESULT {
   super::finish();
   let original: End = crate::detour::function_in(&WIDE_END);
   unsafe { original(surface) }
}

fn calls_of(composer: &Com, make: usize) -> Option<[NonNull<c_void>; 2]> {
   let surface = Com::made(|out| unsafe {
      ask!(composer, make, 8 => u32, 8 => u32, COLORS => u32, FEEDS_ALPHA => u32,
           out => *mut *mut c_void; HRESULT)
   })
   .ok()?;
   let [begin, end] = [BEGIN, END].map(|call| NonNull::new(surface.method(call).cast_mut()));
   Some([begin?, end?])
}

pub fn watch(device: &Com) -> Result<(), String> {
   let library = unsafe { GetModuleHandleW(w!("dcomp.dll")) };
   let compose = (!library.is_null())
      .then(|| unsafe { GetProcAddress(library, s!("DCompositionCreateDevice")) })
      .flatten()
      .ok_or("Windows composes nothing here")?;
   let compose: Compose = unsafe { mem::transmute(compose) };
   let graphics = device
      .cast(&GRAPHICS)
      .ok_or("the device draws no windows")?;
   let composer = Com::made(|out| unsafe { compose(graphics.raw(), &COMPOSER, out) })
      .map_err(|code| format!("no composer, {:#010x}", code.cast_unsigned()))?;
   let [begin, end] = calls_of(&composer, MAKE_SURFACE).ok_or("no surface")?;
   let [wide_begin, wide_end] =
      calls_of(&composer, MAKE_WIDE_SURFACE).map_or([None; 2], |calls| calls.map(Some));
   let hook = |target: Option<NonNull<c_void>>, detour: *mut c_void, slot| {
      let (Some(target), Some(detour)) = (target, NonNull::new(detour)) else {
         return Ok(());
      };
      unsafe { Inline::attach_within(target, detour, slot) }
         .map(|_| ())
         .map_err(|err| err.to_string())
   };
   hook(Some(end), ended_plain as *mut c_void, &PLAIN_END)?;
   hook(
      wide_end.filter(|wide| *wide != end),
      ended_wide as *mut c_void,
      &WIDE_END,
   )?;
   hook(Some(begin), began_plain as *mut c_void, &PLAIN)?;
   hook(
      wide_begin.filter(|wide| *wide != begin),
      began_wide as *mut c_void,
      &WIDE,
   )
}

#[cfg(test)]
mod tests {
   use super::*;

   fn part(at: [i32; 2], from: [i32; 2], size: [i32; 2]) -> Part {
      Part {
         sheet: 1,
         at,
         from,
         size,
      }
   }

   #[test]
   fn a_piece_knows_its_place_in_the_window() {
      let piece = part([1, 47], [600, 300], [229, 159]);
      assert_eq!(piece.place_of([1, 47, 230, 206]), Some([600, 300]));
      assert_eq!(piece.place_of([11, 57, 100, 100]), Some([610, 310]));
      assert_eq!(piece.place_of([0, 47, 230, 206]), None);
      assert_eq!(piece.place_of([1, 47, 231, 206]), None);
      let whole = part([0, 0], [0, 0], [i32::MAX; 2]);
      assert_eq!(whole.place_of([0, 0, 1633, 931]), Some([0, 0]));
   }

   #[test]
   fn a_new_piece_replaces_the_old_one_at_its_place() {
      let mut opened = Vec::new();
      for index in 0..20 {
         remember(&mut opened, part([index, 0], [index, 0], [1, 1]));
      }
      assert_eq!(opened.len(), REMEMBERED);
      remember(&mut opened, part([19, 0], [7, 7], [1, 1]));
      assert_eq!(opened.len(), REMEMBERED);
      assert_eq!(opened.last(), Some(&part([19, 0], [7, 7], [1, 1])));
   }
}
