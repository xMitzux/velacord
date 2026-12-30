pub use crate::raw::velacord::api::web::{
   Answer,
   Method,
   Request,
   WebTrouble,
   fetch,
   needed,
};
use crate::{
   FromJson,
   ToJson,
   app,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missed {
   Nothing,
   Busy,
   Offline,
   Unreadable,
}

impl Missed {
   #[must_use]
   pub const fn sentence(self) -> &'static str {
      match self {
         Self::Nothing => "Nothing found",
         Self::Busy => "The service is busy. Try again in a moment",
         Self::Offline => "The service could not be reached. Check your connection",
         Self::Unreadable => "The service sent an answer that couldn't be read",
      }
   }
}

impl WebTrouble {
   #[must_use]
   pub const fn reason(&self) -> &'static str {
      match self {
         Self::BadUrl => "this address isn't allowed",
         Self::TooSlow => "no answer in time",
         Self::TooBig => "the answer was too large",
         Self::Broken(_) => "no connection",
      }
   }
}

impl Answer {
   #[must_use]
   pub fn read<T: FromJson>(&self) -> Option<T> {
      T::parse(&String::from_utf8_lossy(&self.body))
   }
}

pub async fn load<T: FromJson>(url: impl Into<String>) -> Result<T, Missed> {
   let request = Request::get(url)
      .with("Accept", "application/json")
      .with("User-Agent", "Velacord");
   let url = request.url.clone();
   let missed = |why: &str, missed| {
      app::warn(&format!("{url}: {why}"));
      missed
   };
   let answer = fetch(request)
      .await
      .map_err(|trouble| missed(&String::from(trouble), Missed::Offline))?;
   match answer.status {
      200..300 => {
         answer
            .read()
            .ok_or_else(|| missed("unreadable", Missed::Unreadable))
      },
      404 => Err(Missed::Nothing),
      429 | 503 => Err(Missed::Busy),
      status => Err(missed(&status.to_string(), Missed::Unreadable)),
   }
}

impl Request {
   #[must_use]
   pub fn with(mut self, name: &str, value: &str) -> Self {
      self.headers.push((name.to_owned(), value.to_owned()));
      self
   }

   #[must_use]
   pub fn post_json(url: impl Into<String>, body: &(impl ToJson + ?Sized)) -> Self {
      Self {
         method: Method::Post,
         body: Some(body.to_json().into_bytes()),
         ..Self::get(url)
      }
      .with("content-type", "application/json")
   }

   #[must_use]
   pub fn get(url: impl Into<String>) -> Self {
      Self {
         url:     url.into(),
         method:  Method::Get,
         body:    None,
         headers: Vec::new(),
      }
   }
}

impl From<WebTrouble> for String {
   fn from(trouble: WebTrouble) -> Self {
      match trouble {
         WebTrouble::BadUrl => "bad-url".to_owned(),
         WebTrouble::TooSlow => "too-slow".to_owned(),
         WebTrouble::TooBig => "too-big".to_owned(),
         WebTrouble::Broken(why) => why,
      }
   }
}
