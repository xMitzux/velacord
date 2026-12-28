use std::fs;

use phoenix_hook::image::Image;

pub use self::frames::{
   force_redraw,
   request_frames,
};
#[cfg(x86_desktop)] pub use self::frames::frame_again;
pub use crate::shortcuts::linux::tap_modifiers;
use crate::located::LazyIndex;

mod display;
mod frames;
mod video;

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   video::install(image, ix);
   display::install(image, ix);
   frames::install(image, ix);
}

fn name_of(release: &str) -> Option<&str> {
   let name = release
      .lines()
      .find_map(|line| line.strip_prefix("PRETTY_NAME="))?;
   Some(name.trim_matches('"'))
}

pub fn system() -> String {
   let release = fs::read_to_string("/etc/os-release").unwrap_or_default();
   let kernel = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
   let name = name_of(&release).unwrap_or("Linux");
   format!("{name}, kernel {}", kernel.trim())
}
