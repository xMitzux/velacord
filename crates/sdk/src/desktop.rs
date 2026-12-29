pub use crate::raw::velacord::api::desktop::{
   Cover,
   CoverFace,
   Hotkey,
   MemoryUse,
   Shade,
   TextScreen,
   Waiting,
   clean_logs,
   clear_pictures,
   idle_ms,
   in_front,
   keep_off_captures,
   memory,
   minimized,
   random,
   restart_hidden,
   running,
   show_text,
   to_front,
   trim_memory,
};
use crate::{
   Trouble,
   raw::velacord::api::desktop,
   screen::Keys,
};

pub fn add_hotkey(tag: impl Into<u32>, keys: &Keys) -> Result<Hotkey, Trouble> {
   desktop::add_hotkey(tag.into(), keys)
}

pub fn show_cover(tag: impl Into<u32>, face: &CoverFace) -> Result<Cover, Trouble> {
   desktop::show_cover(tag.into(), face)
}
