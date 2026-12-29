use super::{
   hooks::REQUESTS,
   sessions,
};
use crate::{
   remote::{
      self,
      Trace,
   },
   wasm::rest::intercept_request,
};

pub enum RequestVerdict {
   Pass,
   Drop,
   Replace(Vec<u8>),
   Respond { status: u16, body: Vec<u8> },
}

#[must_use]
pub fn watch_request(
   method: &str,
   url: &str,
   headers: &[(String, String)],
   body: &[u8],
) -> RequestVerdict {
   sessions::remember(url, headers);
   let Some(path) = super::api_path(url) else {
      return RequestVerdict::Pass;
   };
   remote::record(&Trace::Http {
      method,
      path: path.split('?').next().unwrap_or(path),
      bytes: body.len(),
   });
   let hooks = REQUESTS.matching(method, path);
   if hooks.is_empty() {
      return RequestVerdict::Pass;
   }
   intercept_request(&hooks, method, path, body)
}
