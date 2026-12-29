pub use crate::raw::velacord::api::web::{
   Answer,
   Method,
   Request,
   WebTrouble,
   fetch,
   needed,
};

impl Request {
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
