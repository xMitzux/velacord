use std::sync::Arc;

use wasmtime::component::{
   Accessor,
   HasSelf,
};

use super::{
   Guest,
   bindings::velacord::plugin::{
      http::{
         self,
         FetchError,
         Method,
         Request,
         Response,
      },
      ui::{
         self,
         UiError,
      },
   },
   calls::owner,
   session::off_thread,
};
use crate::fetch;

const NO_REDIRECT: &str = "x-velacord-no-redirect";

const fn method(method: Method) -> &'static str {
   match method {
      Method::Delete => "DELETE",
      Method::Get => "GET",
      Method::Head => "HEAD",
      Method::Patch => "PATCH",
      Method::Post => "POST",
      Method::Put => "PUT",
   }
}

fn prepared(request: Request) -> (fetch::Request, bool) {
   let mut headers = request.headers;
   let asked = headers.len();
   headers.retain(|(name, _)| !name.eq_ignore_ascii_case(NO_REDIRECT));
   let stays = headers.len() < asked;
   let request = fetch::Request {
      method: method(request.method).to_owned(),
      url: request.url,
      headers,
      body: request.body,
      follow_redirects: false,
   };
   (request, stays)
}

impl From<fetch::FetchError> for FetchError {
   fn from(err: fetch::FetchError) -> Self {
      match err {
         fetch::FetchError::TooLarge { .. } => Self::TooLarge,
         fetch::FetchError::NotHttp { .. } | fetch::FetchError::Redirected { .. } => Self::BadUrl,
         other => Self::Network(other.to_string()),
      }
   }
}

impl http::Host for Guest {
   fn require_grant(&mut self) {}

   fn open_url(&mut self, url: String) -> Result<(), UiError> {
      ui::Host::open_url(self, url)
   }
}

impl<T: Send> http::HostWithStore<T> for HasSelf<Guest> {
   async fn fetch(accessor: &Accessor<T, Self>, request: Request) -> Result<Response, FetchError> {
      let plugin = owner(accessor);
      if !plugin.permissions.fetch(&request.url) {
         return Err(FetchError::BadUrl);
      }
      let (request, stays) = prepared(request);
      let permissions = Arc::clone(&plugin.permissions);
      let answer = off_thread(&plugin, move || {
         if stays {
            fetch::send(&request)
         } else {
            fetch::send_within(request, |url| permissions.fetch(url))
         }
      });
      let answer = answer
         .await
         .ok_or_else(|| FetchError::Network("no thread".to_owned()))??;
      Ok(Response {
         status:  answer.status.try_into().unwrap_or_default(),
         headers: answer.headers,
         body:    answer.body,
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_redirect_mark_never_leaves_the_computer() {
      let request = |headers: &[&str]| {
         let headers = headers
            .iter()
            .map(|name| ((*name).to_owned(), "1".to_owned()));
         Request {
            method:  Method::Patch,
            url:     "https://a.dev".to_owned(),
            headers: headers.collect(),
            body:    None,
         }
      };
      let (sent, stays) = prepared(request(&["Accept", "X-Velacord-No-Redirect"]));
      assert!(stays && !sent.follow_redirects);
      assert_eq!(sent.headers, [("Accept".to_owned(), "1".to_owned())]);
      assert_eq!(sent.method, "PATCH");
      assert!(!prepared(request(&["Accept"])).1);
   }
}
