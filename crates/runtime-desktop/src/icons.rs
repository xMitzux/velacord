use std::{
   collections::HashMap,
   sync::{
      LazyLock,
      OnceLock,
      PoisonError,
      RwLock,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::IconSpec;
use phoenix_sigs::locate::svg::asset_load;

use crate::gpui;

#[repr(C)]
struct Loaded {
   cap: usize,
   ptr: *mut u8,
   len: usize,
}

type AssetLoadFn = unsafe extern "C" fn(*mut Loaded, *const u8, usize) -> *mut Loaded;

const PREFIX: &str = "velacord/icons/";
const MAX_SVG: usize = 64 * 1024;
const MAX_ICONS: usize = 1024;

static ORIG_LOAD: OnceLock<AssetLoadFn> = OnceLock::new();
type Icons = HashMap<&'static str, Box<[u8]>>;

static ICONS: LazyLock<RwLock<Icons>> = LazyLock::new(|| RwLock::new(HashMap::new()));

pub fn ready() -> bool {
   ORIG_LOAD.get().is_some() && gpui::svg_ready()
}

pub fn register(svg: &str) -> Option<&'static str> {
   if !ready() || svg.is_empty() || svg.len() > MAX_SVG || !svg.contains("<svg") {
      return None;
   }
   let path = format!("{PREFIX}{:016x}.svg", fnv1a(svg.as_bytes()));
   let mut icons = ICONS.write().unwrap_or_else(PoisonError::into_inner);
   if let Some((&known, _)) = icons.get_key_value(path.as_str()) {
      return Some(known);
   }
   if icons.len() >= MAX_ICONS {
      return None;
   }
   let path = gpui::intern_str(&path);
   icons.insert(path, svg.as_bytes().into());
   drop(icons);
   Some(path)
}

pub fn path(icon: &IconSpec) -> Option<&'static str> {
   match icon {
      IconSpec::Svg(svg) => register(svg),
      IconSpec::Mana(name) => {
         let name = crate::context_menu::mana_name(name)?;
         ready().then(|| gpui::intern_str(&format!("icons/{name}.svg")))
      },
      IconSpec::Url(_) => None,
   }
}

fn fnv1a(bytes: &[u8]) -> u64 {
   bytes.iter().fold(0xCBF2_9CE4_8422_2325, |hash, &byte| {
      (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
   })
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   if !gpui::svg_ready() {
      return;
   }
   gpui::locate_img(ix);
   let found = crate::located::get("svg::asset_load", || asset_load(ix));
   let load = match found {
      Ok(load) => load,
      Err(err) => {
         log::warn!("desktop icons: {err}, icons fall back to text");
         return;
      },
   };
   if let Some(orig) = unsafe {
      crate::hook_sret::<AssetLoadFn>(
         image,
         load,
         load_detour as *const () as usize,
         "desktop icons: asset loader hook failed",
      )
   } {
      let _ = ORIG_LOAD.set(orig);
      log::info!("desktop icons: hooked the asset loader @ {load:#x}");
   }
}

unsafe extern "C" fn load_detour(sret: *mut Loaded, path: *const u8, len: usize) -> *mut Loaded {
   if !path.is_null() && len > PREFIX.len() && len < 128 && !sret.is_null() {
      let bytes = unsafe { std::slice::from_raw_parts(path, len) };
      if bytes.starts_with(PREFIX.as_bytes())
         && let Ok(path) = std::str::from_utf8(bytes)
         && let Some(owned) = copy_icon(path)
      {
         unsafe { sret.write(owned) };
         return sret;
      }
   }
   if !path.is_null() && len < 128 && !sret.is_null() {
      let bytes = unsafe { std::slice::from_raw_parts(path, len) };
      if bytes.starts_with(b"emoji/")
         && let Ok(path) = std::str::from_utf8(bytes)
         && let Some(picture) = crate::emoji_style::picture(path)
         && let Some(owned) = copy_bytes(&picture)
      {
         unsafe { sret.write(owned) };
         return sret;
      }
   }
   let Some(orig) = ORIG_LOAD.get().copied() else {
      return sret;
   };
   unsafe { orig(sret, path, len) }
}

fn copy_icon(path: &str) -> Option<Loaded> {
   let svg = ICONS
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .get(path)?
      .clone();
   copy_bytes(&svg)
}

fn copy_bytes(bytes: &[u8]) -> Option<Loaded> {
   let ptr = gpui::host_alloc(bytes.len().max(1), 1)?;
   unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len()) };
   Some(Loaded {
      cap: bytes.len(),
      ptr,
      len: bytes.len(),
   })
}
