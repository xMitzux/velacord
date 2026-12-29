use velacord_sdk_macros::Named;

pub use crate::raw::velacord::api::marks::{
   Art,
   Drawing,
   Film,
   Marker,
   Piece,
   Symbol,
};
use crate::{
   Trouble,
   raw::velacord::api::marks,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Named)]
#[non_exhaustive]
pub enum Place {
   AuthorName,
   AuthorRole,
   ChannelEnd,
   ChannelStart,
   MemberName,
   MentionName,
   MessageContent,
   MessageContentAbove,
   MessageContentMarkup,
   MessageHeader,
   MessageText,
   ReactionFaces,
   ServerTooltip,
}

pub fn add(tag: impl Into<u32>, place: impl AsRef<str>, order: i32) -> Result<Marker, Trouble> {
   marks::add(tag.into(), place.as_ref(), order)
}

pub fn add_section(tag: impl Into<u32>, title: &str, order: i32) -> Result<Marker, Trouble> {
   marks::add_section(tag.into(), title, order)
}
