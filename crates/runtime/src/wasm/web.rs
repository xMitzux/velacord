use std::sync::Arc;

use wasmtime::component::{
   Accessor,
   HasSelf,
};

use super::{
   Guest,
   bindings::velacord::api::web::{
      Answer,
      Host,
      HostWithStore,
      Method,
      Request,
      WebTrouble,
   },
   calls::owner,
   session::aside,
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
      redirects: false,
   };
   (request, stays)
}

impl From<fetch::FetchTrouble> for WebTrouble {
   fn from(err: fetch::FetchTrouble) -> Self {
      match err {
         fetch::FetchTrouble::TooLarge { .. } => Self::TooBig,
         fetch::FetchTrouble::NotHttp { .. } | fetch::FetchTrouble::Redirected { .. } => {
            Self::BadUrl
         },
         other => Self::Broken(other.to_string()),
      }
   }
}

impl Host for Guest {
   fn needed(&mut self) {}
}

impl<T: Send> HostWithStore<T> for HasSelf<Guest> {
   async fn fetch(accessor: &Accessor<T, Self>, request: Request) -> Result<Answer, WebTrouble> {
      let plugin = owner(accessor);
      if !plugin.permissions.fetch(&request.url) {
         return Err(WebTrouble::BadUrl);
      }
      let (request, stays) = prepared(request);
      let permissions = Arc::clone(&plugin.permissions);
      let answer = aside(&plugin, move || {
         if stays {
            fetch::send(&request)
         } else {
            fetch::send_checked(request, |url| permissions.fetch(url))
         }
      });
      let answer = answer
         .await
         .ok_or_else(|| WebTrouble::Broken("no thread".to_owned()))??;
      Ok(Answer {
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
      assert!(stays && !sent.redirects);
      assert_eq!(sent.headers, [("Accept".to_owned(), "1".to_owned())]);
      assert_eq!(sent.method, "PATCH");
      assert!(!prepared(request(&["Accept"])).1);
   }
}
