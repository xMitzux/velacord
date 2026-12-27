mod answer;
mod hooks;
mod requests;
mod responses;
mod sessions;

use std::time::Duration;

pub use hooks::{
   RequestFilter,
   add_request_hook,
   add_response_hook,
   remove_request_hook,
   remove_response_hook,
};
pub use requests::{
   RequestAction,
   observe_request,
};
pub use responses::{
   Checked,
   InFlight,
   check_response,
   log_response_headers,
   run_response_hooks,
   take_response,
   track_response,
   watch_logged,
   watch_response,
};
use serde_json::{
   Map,
   Value,
};
pub use sessions::{
   Account,
   session_request,
   signed_in,
   token_of,
};

use crate::{
   Platform,
   fetch::Response,
};

pub const TIMEOUT: Duration = Duration::from_secs(30);
pub const AUTHORIZE_TIMEOUT: Duration = Duration::from_mins(10);

#[derive(Debug, flub::Error)]
pub enum DiscordError {
   #[error("phoenix has not started")]
   NotStarted,
   #[error("Phoenix has not made an API request as this account yet, so there is no session")]
   NoSession,
   #[error("Phoenix's bridge is not up yet")]
   NoBridge,
   #[error("Phoenix's host names are not read yet")]
   NoHostNames,
   #[error("this platform cannot reach Phoenix's session yet")]
   Unsupported,
   #[error("{path}: not a path under the API base")]
   Path { path: String },
   #[error("{path}: no answer in {} seconds", TIMEOUT.as_secs())]
   Timeout { path: String },
   #[error("{path}: {message}")]
   Network { path: String, message: String },
   #[error("this client has no command layer, or no account has signed in yet")]
   NoCommands,
   #[error("{name} waits on Discord's async runtime, which plugins cannot run yet")]
   CommandPending { name: String },
   #[error("{name}: {message}")]
   Command { name: String, message: String },
   #[error("authorize: could not open Phoenix's authorize screen: {message}")]
   Open { message: String },
   #[error("authorize: the user declined")]
   Declined,
   #[error("authorize: the user did not authorize in {} minutes", AUTHORIZE_TIMEOUT.as_secs() / 60)]
   NotAuthorized,
}

fn platform() -> Result<&'static dyn Platform, DiscordError> {
   crate::platform().ok_or(DiscordError::NotStarted)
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
pub fn api_path(url: &str) -> Option<&str> {
   let (_, path) = api(url)?;
   path.starts_with('/').then_some(path)
}

pub fn send(
   method: &str,
   path: &str,
   headers: Vec<(String, String)>,
   body: Vec<u8>,
) -> Result<Response, DiscordError> {
   platform()?.discord(method, path, headers, body)
}

pub fn command(name: &str, args: &str) -> Result<String, DiscordError> {
   let failed = |message: String| {
      let name = name.to_owned();
      DiscordError::Command { name, message }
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

pub struct Authorization {
   pub client_id:     String,
   pub redirect_uri:  String,
   pub scopes:        Vec<String>,
   pub response_type: String,
}

pub fn authorize(request: &Authorization) -> Result<String, DiscordError> {
   platform()?.authorize(request)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn an_api_address_has_a_version() {
      let url = "https://discord.com/api/v9/users/@me?x=/api/v1/";
      assert_eq!(api(url).unwrap().0, "https://discord.com/api/v9");
      assert_eq!(api_path(url), Some("/users/@me?x=/api/v1/"));
      for other in [
         "https://discord.com/users/1",
         "https://discord.com/api/v/users/1",
         "https://discord.com/api/v9",
         "https://discord.com/api/v9users/1",
         "http://discord.com/api/v9/users/1",
      ] {
         assert_eq!(api_path(other), None, "{other}");
      }
   }
}
