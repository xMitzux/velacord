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
   Tree,
   Trouble,
   app,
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

fn pause(seconds: Option<f64>) -> u32 {
   let wait = seconds.unwrap_or(5.0) * 1000.0;
   wait.clamp(500.0, 60_000.0) as u32 + 250
}

impl Answer {
   #[must_use]
   pub const fn went_well(&self) -> bool {
      matches!(self.status, 200..300)
   }

   #[must_use]
   pub fn wait(&self) -> u32 {
      let answer = self.body.tree();
      pause(answer.and_then(|answer| answer.number("retry_after")))
   }

   #[must_use]
   pub fn read<T: FromJson>(&self) -> Option<T> {
      T::from_packed(self.body.pull(&T::SHAPE.text()))
   }
}

#[must_use]
pub fn explain(trouble: &Trouble, subject: &str) -> String {
   match trouble {
      Trouble::NotReady => "Discord is still starting. Try again in a moment.".to_owned(),
      Trouble::Offline => "Discord could not be reached. Try again later.".to_owned(),
      _ => format!("Couldn't load {subject}"),
   }
}

#[must_use]
pub fn refused(status: u16, subject: &str) -> String {
   match status {
      401 | 403 => format!("You don't have access to {subject}"),
      404 => format!("Discord couldn't find {subject}"),
      429 => "Discord asked to slow down. Try again in a few seconds.".to_owned(),
      _ => format!("Couldn't load {subject} right now"),
   }
}

pub async fn finish(
   method: Method,
   path: impl Into<String>,
   body: Option<String>,
) -> Result<Answer, String> {
   let answer = send(method, path.into(), body)
      .await
      .map_err(|trouble| format!("Discord couldn't be reached ({})", trouble.name()))?;
   if answer.went_well() {
      return Ok(answer);
   }
   Err(format!("Discord's answer was {}", answer.status))
}

pub async fn load(path: impl Into<String>, subject: &str) -> Result<Tree, String> {
   let path = path.into();
   let answer = match get(path.clone()).await {
      Ok(answer) => answer,
      Err(trouble) => {
         app::warn(&format!("{path}: {}", trouble.name()));
         return Err(explain(&trouble, subject));
      },
   };
   if !answer.went_well() {
      app::warn(&format!("{path}: Discord's answer was {}", answer.status));
      return Err(refused(answer.status, subject));
   }
   answer
      .body
      .tree()
      .ok_or_else(|| format!("Couldn't read {subject}"))
}

#[must_use]
pub fn asked(query: &[(String, String)], name: &str) -> Option<String> {
   let mut given = query.iter().filter(|(key, _)| key == name);
   given.next().map(|(_, value)| value.clone())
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
   fn a_break_is_never_endless() {
      for (seconds, wait) in [
         (Some(1.682), 1932),
         (Some(11.0), 11_250),
         (Some(0.0), 750),
         (Some(900.0), 60_250),
         (None, 5250),
      ] {
         assert_eq!(pause(seconds), wait, "{seconds:?}");
      }
   }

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
