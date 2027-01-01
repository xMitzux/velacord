pub use crate::raw::velacord::api::lock_screen::{
   Face,
   Lock,
   Mood,
   from_start,
   is_waiting,
};
use crate::{
   Trouble,
   raw::velacord::api::lock_screen,
};

pub fn lock_now(tag: impl Into<u32>, face: &Face) -> Result<Lock, Trouble> {
   lock_screen::lock_now(tag.into(), face)
}
