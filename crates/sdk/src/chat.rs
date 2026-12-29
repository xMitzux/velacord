pub use crate::raw::velacord::api::chat::{
   Completion,
   Gesture,
   Lens,
   Tap,
   Watch,
   blur,
   complete,
   forget_areas,
   lens_now,
   louder,
   pick_areas,
   set_lens,
   show_areas,
};
use crate::{
   Trouble,
   raw::velacord::api::chat,
};

pub fn watch_taps(tag: impl Into<u32>, tap: Tap) -> Result<Watch, Trouble> {
   chat::watch_taps(tag.into(), tap)
}

pub fn watch_joins(tag: impl Into<u32>) -> Result<Watch, Trouble> {
   chat::watch_joins(tag.into())
}
