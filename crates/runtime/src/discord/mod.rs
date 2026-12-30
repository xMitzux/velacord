mod answer;
mod hooks;
mod requests;
mod responses;
mod sessions;

use std::time::Duration;

pub use hooks::{
   CallFilter,
   unwatch_requests,
   unwatch_responses,
   watch_requests,
   watch_responses,
};
pub use requests::{
   RequestVerdict,
   watch_request,
};
pub use responses::{
   Checked,
   PendingCall,
   check_response,
   claim_response,
   expect_response,
   follow_response,
   note_response_headers,
   tell_response_watchers,
   watch_call,
};
use serde_json::{
   Map,
   Value,
};
pub use sessions::{
   Account,
   has_login,
   request_in_session,
   token_of,
};

use crate::{
   Platform,
   fetch::Response,
};

pub const TIMEOUT: Duration = Duration::from_secs(30);
pub const AUTHORIZE_LIMIT: Duration = Duration::from_mins(10);

#[derive(Debug, flub::Error)]
pub enum ApiFault {
   #[error("Discord isn't up yet")]
   NotStarted,
   #[error(
      "Discord hasn't asked its API for anything on this account so far, so its session isn't \
       known"
   )]
   NoSession,
   #[error("Discord's session can't be reached on this system so far")]
   Unsupported,
   #[error("{path} doesn't belong to Discord's API")]
   Path { path: String },
   #[error("{path} gave no answer within {} seconds", TIMEOUT.as_secs())]
   Timeout { path: String },
   #[error("{path}: {message}")]
   Network { path: String, message: String },
   #[error("this client has no command layer, or no account has signed in yet")]
   NoCommands,
   #[error("{name} waits on Discord's async runtime, which plugins cannot run yet")]
   CommandPending { name: String },
   #[error("{name}: {message}")]
   Command { name: String, message: String },
   #[error("the question to authorize was turned down")]
   Declined,
}

fn platform() -> Result<&'static dyn Platform, ApiFault> {
   crate::platform().ok_or(ApiFault::NotStarted)
}

fn api(url: &str) -> Option<(&str, &str)> {
   const START: &str = "/api/v";
   let version = url.find(START)? + START.len();
   let digits = url[version..]
      .bytes()
      .take_while(u8::is_ascii_digit)
      .count();
   let is_api = digits > 0 && url.starts_with("https://");
   is_api.then(|| url.split_at(version + digits))
}

#[must_use]
pub fn path_in_api(url: &str) -> Option<&str> {
   let (_, path) = api(url)?;
   path.starts_with('/').then_some(path)
}

pub fn send(
   method: &str,
   path: &str,
   headers: Vec<(String, String)>,
   body: Vec<u8>,
) -> Result<Response, ApiFault> {
   platform()?.discord(method, path, headers, body)
}

pub fn command(name: &str, args: &str) -> Result<String, ApiFault> {
   let failed = |message: String| {
      let name = name.to_owned();
      ApiFault::Command { name, message }
   };
   let mut request: Map<String, Value> = serde_json::from_str(args)
      .map_err(|error| failed(format!("arguments are not a JSON object: {error}")))?;
   request.insert("type".to_owned(), name.into());
   let request = Value::Object(request).to_string();
   let reply = platform()?.command(name, &request)?;
   let mut reply: Map<String, Value> = serde_json::from_str(&reply).unwrap_or_default();
   match (reply.remove("ok"), reply.remove("error")) {
      (Some(answer), _) => Ok(answer.to_string()),
      (None, Some(Value::String(problem))) => Err(failed(problem)),
      _ => Err(failed("the reply has neither ok nor error".to_owned())),
   }
}

pub struct AppConsent {
   pub client_id:   String,
   pub return_to:   String,
   pub scopes:      Vec<String>,
   pub answer_type: String,
}

pub fn authorize(request: &AppConsent) -> Result<String, ApiFault> {
   platform()?.authorize(request)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn an_api_address_has_a_version() {
      let url = "https://discord.com/api/v9/users/@me?x=/api/v1/";
      assert_eq!(api(url).unwrap().0, "https://discord.com/api/v9");
      assert_eq!(path_in_api(url), Some("/users/@me?x=/api/v1/"));
      for other in [
         "https://discord.com/users/1",
         "https://discord.com/api/v/users/1",
         "https://discord.com/api/v9",
         "https://discord.com/api/v9users/1",
         "http://discord.com/api/v9/users/1",
      ] {
         assert_eq!(path_in_api(other), None, "{other}");
      }
   }
}
