use std::{
   collections::HashMap,
   sync::{
      Arc,
      LazyLock,
      PoisonError,
      RwLock,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::IconChoice;
use phoenix_sigs::locate::svg::loads_asset;

use crate::{
   context_menu::discords_name_for,
   detour::Original,
   emoji_style,
   gpui,
   host::{
      Parts,
      words_at,
   },
   located::{
      self,
      LazyMap,
      OrWarn,
   },
};

type Load = unsafe extern "C" fn(*mut Parts, *const u8, usize) -> *mut Parts;

static LOAD: Original<Load> = Original::new();
static OWN: LazyLock<RwLock<Icons>> = LazyLock::new(RwLock::default);

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   if !gpui::can_draw_svg() {
      return;
   }
   gpui::find_img_parts(ix);
   let target = located::get("svg::loads_asset", || loads_asset(ix));
   let Some(target) = target.or_warn("desktop icons", "icons show as text") else {
      return;
   };
   let what = "icons: can't follow how files are loaded";
   if unsafe { LOAD.at_builder(image, target, load, what) } {
      log::info!("icons: following how files are loaded at {target:#x}");
   }
}

pub fn ready() -> bool {
   LOAD.is_hooked() && gpui::can_draw_svg()
}

pub fn path(icon: &IconChoice) -> Option<&'static str> {
   match icon {
      IconChoice::Url(_) => None,
      IconChoice::Svg(svg) => register(svg),
      IconChoice::Mana(name) => {
         let name = discords_name_for(name).filter(|_| ready())?;
         Some(gpui::intern_str(&format!("icons/{name}.svg")))
      },
   }
}

pub fn register(svg: &str) -> Option<&'static str> {
   if !ready() {
      return None;
   }
   let mut own = OWN.write().unwrap_or_else(PoisonError::into_inner);
   own.path_behind(svg)
}

#[derive(Default)]
struct Icons {
   paths:    HashMap<Arc<str>, &'static str>,
   pictures: Vec<Arc<str>>,
}

impl Icons {
   const FOLDER: &str = "velacord/icons/";
   const LONGEST: usize = 64 * 1024;
   const MOST: usize = 1024;

   fn path_behind(&mut self, svg: &str) -> Option<&'static str> {
      if let Some(&known) = self.paths.get(svg) {
         return Some(known);
      }
      let is_picture = svg.contains("<svg") && svg.len() <= Self::LONGEST;
      let index = self.pictures.len();
      if !is_picture || index == Self::MOST {
         return None;
      }
      let path = gpui::intern_str(&format!("{}{index}.svg", Self::FOLDER));
      let svg = Arc::<str>::from(svg);
      self.pictures.push(Arc::clone(&svg));
      self.paths.insert(svg, path);
      Some(path)
   }

   fn at(&self, path: &str) -> Option<Arc<str>> {
      let name = path.strip_prefix(Self::FOLDER)?;
      let index = name.strip_suffix(".svg")?.parse::<usize>().ok()?;
      self.pictures.get(index).cloned()
   }
}

fn picture(path: &str) -> Option<Parts> {
   if path.starts_with("emoji/") {
      return gpui::host_copy(&emoji_style::picture(path)?);
   }
   let own = OWN.read().unwrap_or_else(PoisonError::into_inner);
   let svg = own.at(path)?;
   drop(own);
   gpui::host_copy(svg.as_bytes())
}

unsafe extern "C" fn load(out: *mut Parts, path: *const u8, len: usize) -> *mut Parts {
   const LONGEST: usize = 127;

   let own = (len <= LONGEST && !out.is_null())
      .then(|| unsafe { words_at(path, len) })
      .flatten()
      .and_then(picture);
   let Some(own) = own else {
      return unsafe { LOAD.function()(out, path, len) };
   };
   unsafe { out.write(own) };
   out
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_same_picture_keeps_its_path() {
      let mut icons = Icons::default();
      let first = icons.path_behind("<svg>1</svg>").unwrap();
      let second = icons.path_behind("<svg>2</svg>").unwrap();
      assert_ne!(first, second);
      assert_eq!(icons.path_behind("<svg>1</svg>"), Some(first));
      assert_eq!(icons.at(first).as_deref(), Some("<svg>1</svg>"));
      assert_eq!(icons.at(second).as_deref(), Some("<svg>2</svg>"));
      for other in [
         "icons/0.svg",
         "velacord/icons/2.svg",
         "velacord/icons/0",
         "velacord/icons/x.svg",
      ] {
         assert_eq!(icons.at(other), None);
      }
   }

   #[test]
   fn only_so_many_real_pictures_are_kept() {
      let mut icons = Icons::default();
      assert_eq!(icons.path_behind(""), None);
      assert_eq!(icons.path_behind("<b>text</b>"), None);
      assert_eq!(
         icons.path_behind(&format!("<svg>{}</svg>", "x".repeat(Icons::LONGEST))),
         None
      );
      for index in 0..Icons::MOST {
         assert!(icons.path_behind(&format!("<svg>{index}</svg>")).is_some());
      }
      assert_eq!(icons.path_behind("<svg>more</svg>"), None);
      assert!(icons.path_behind("<svg>7</svg>").is_some());
   }
}
