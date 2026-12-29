pub use crate::raw::velacord::api::typing::{
   Input,
   Moment,
   Stroke,
   Watch,
};
use crate::{
   Trouble,
   raw::velacord::api::typing,
};

pub fn follow(tag: impl Into<u32>, moment: Moment) -> Result<Watch, Trouble> {
   typing::follow(tag.into(), moment)
}
