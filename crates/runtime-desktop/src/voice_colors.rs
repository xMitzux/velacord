use std::{
   cell::Cell,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::voice_name::voice_name;

type RowFn = unsafe extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize, usize) -> usize;
type NameColorFn = unsafe extern "C" fn(usize, usize, usize) -> usize;

const ROW_USER: usize = 72;
const MUTED_SLOT: usize = 0x1FC;
const SMALLEST_ID: u64 = 1 << 32;

static ROW: OnceLock<RowFn> = OnceLock::new();
static NAME_COLOR: OnceLock<NameColorFn> = OnceLock::new();

thread_local! {
   static USER: Cell<Option<u64>> = const { Cell::new(None) };
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("voice_name::color", || voice_name(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("voice name colors: {err}");
         return;
      },
   };
   let Some(name_color) = (unsafe {
      crate::hook::<NameColorFn>(
         image,
         found.name_color,
         name_color_detour as *const () as usize,
         "voice name colors: color hook failed",
      )
   }) else {
      return;
   };
   let _ = NAME_COLOR.set(name_color);
   let Some(row) = (unsafe {
      crate::hook::<RowFn>(image, found.row, row_detour as *const () as usize, "voice name colors: row hook failed")
   }) else {
      return;
   };
   let _ = ROW.set(row);
   log::info!("voice name colors: hooked @ {:#x}, row @ {:#x}", found.name_color, found.row);
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn row_detour(
   a1: usize,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
   a8: usize,
   a9: usize,
) -> usize {
   let row = *ROW.get().expect("a detour only runs once hooked");
   let user = (a5 != 0)
      .then(|| unsafe { (a5 as *const u8).add(ROW_USER).cast::<u64>().read_unaligned() })
      .filter(|&user| user >= SMALLEST_ID);
   let before = USER.replace(user);
   let result = unsafe { row(a1, a2, a3, a4, a5, a6, a7, a8, a9) };
   USER.set(before);
   result
}

unsafe fn muted_slot(theme: usize) -> Option<*mut u32> {
   if theme == 0 {
      return None;
   }
   let tag = unsafe { (theme as *const usize).read_unaligned() };
   let base = unsafe { (theme as *const usize).add(1).read_unaligned() };
   if base == 0 {
      return None;
   }
   let colors = match tag {
      0 => base,
      1 => base + 0x70,
      _ => base + 0x10,
   };
   Some((colors + MUTED_SLOT) as *mut u32)
}

unsafe extern "C" fn name_color_detour(out: usize, div: usize, captures: usize) -> usize {
   let name_color = *NAME_COLOR.get().expect("a detour only runs once hooked");
   let tint = USER.get().and_then(crate::mention_colors::voice_tint);
   let Some(color) = tint.filter(|_| captures != 0) else {
      return unsafe { name_color(out, div, captures) };
   };
   let rgba = ((color & 0x00FF_FFFF) << 8) | 0xFF;
   unsafe {
      let fields = captures as *const usize;
      let normal = fields.add(1).read_unaligned() as *mut u32;
      let muted = muted_slot(fields.add(2).read_unaligned());
      let saved_normal = (!normal.is_null()).then(|| normal.read_unaligned());
      let saved_muted = muted.map(|slot| slot.read_unaligned());
      if saved_normal.is_some() {
         normal.write_unaligned(rgba);
      }
      if let Some(slot) = muted {
         slot.write_unaligned(rgba);
      }
      let result = name_color(out, div, captures);
      if let Some(saved) = saved_normal {
         normal.write_unaligned(saved);
      }
      if let (Some(slot), Some(saved)) = (muted, saved_muted) {
         slot.write_unaligned(saved);
      }
      result
   }
}
