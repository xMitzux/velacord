use velacord_sdk_macros::Named;

pub use crate::raw::velacord::api::{
   rest::{
      Answer,
      Body,
      Method,
      Request,
      Route,
      SavedGif,
      Target,
      Watch,
      get,
      saved_gifs,
   },
   rest_edit::{
      Parcel,
      answer_instead,
      authorize,
      call,
      send,
      upload,
   },
};
use crate::{
   FromJson,
   raw::velacord::api::{
      rest,
      rest_edit,
   },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Named)]
#[non_exhaustive]
pub enum Endpoint {
   Attachments,
   Badges,
   Message,
   Messages,
   Pins,
   Profile,
   Reaction,
   Relationships,
   Search,
   Typing,
}

impl From<Endpoint> for Target {
   fn from(endpoint: Endpoint) -> Self {
      Self::Named(endpoint.name().to_owned())
   }
}

impl Target {
   #[must_use]
   pub fn under(prefix: &str, end: Option<&str>) -> Self {
      match end {
         Some(end) => Self::Around((prefix.to_owned(), end.to_owned())),
         None => Self::Path(prefix.to_owned()),
      }
   }
}

impl Route {
   pub fn to(target: impl Into<Target>) -> Self {
      Self {
         target: target.into(),
         method: None,
      }
   }

   #[must_use]
   pub fn only(self, method: Method) -> Self {
      Self {
         method: Some(method),
         ..self
      }
   }
}

impl Answer {
   #[must_use]
   pub const fn went_well(&self) -> bool {
      matches!(self.status, 200..300)
   }

   #[must_use]
   pub fn read<T: FromJson>(&self) -> Option<T> {
      T::from_packed(self.body.pull(&T::SHAPE.text()))
   }
}

pub fn follow(tag: impl Into<u32>, route: &Route) -> Watch {
   rest::follow(tag.into(), route)
}

pub fn hold_requests(tag: impl Into<u32>, route: &Route) -> Watch {
   rest_edit::hold_requests(tag.into(), route)
}

pub fn hold_answers(tag: impl Into<u32>, route: &Route) -> Watch {
   rest_edit::hold_answers(tag.into(), route)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_missing_end_makes_a_whole_path() {
      assert!(matches!(
         Target::under("/channels/", None),
         Target::Path(path) if path == "/channels/"
      ));
      assert!(matches!(
         Target::under("/channels/", Some("/messages")),
         Target::Around((start, end)) if start == "/channels/" && end == "/messages"
      ));
   }
}
