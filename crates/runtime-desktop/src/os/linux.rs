use std::fs;

use phoenix_hook::image::Image;

pub use self::frames::force_redraw;
use crate::located::LazyMap;
pub use crate::shortcuts::linux::modifiers_held;

mod display;
mod frames;
mod video;

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   video::install(image, ix);
   display::install(image, ix);
   frames::install(image, ix);
}

fn label_for(release: &str) -> Option<&str> {
   let name = release
      .lines()
      .find_map(|line| line.strip_prefix("PRETTY_NAME="))?;
   Some(name.trim_matches('"'))
}

pub fn system() -> String {
   let release = fs::read_to_string("/etc/os-release").unwrap_or_default();
   let kernel = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
   let name = label_for(&release).unwrap_or("Linux");
   format!("{name}, kernel {}", kernel.trim())
}
