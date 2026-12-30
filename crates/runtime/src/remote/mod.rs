mod events;
mod guard;
mod http;
mod routes;
mod shell;
mod shown;

use serde::Serialize;

pub(crate) use self::http::undo_percent;
pub use self::{
   events::{
      Trace,
      empty_events,
      record,
   },
   guard::fresh_token,
   http::{
      Request,
      value_in_query,
   },
   shell::{
      check_token,
      enabled,
      link_to_dashboard,
      set_enabled,
      set_flag,
      start_if_needed,
   },
};
use crate::ButtonSpot;

pub type Reply = (&'static str, &'static str, Vec<u8>);

const OK: &str = "200 OK";
const BAD_REQUEST: &str = "400 Bad Request";
const FORBIDDEN: &str = "403 Forbidden";
const NOT_FOUND: &str = "404 Not Found";
const CONFLICT: &str = "409 Conflict";
const UNPROCESSABLE: &str = "422 Unprocessable Entity";
const FAILED: &str = "500 Internal Server Error";

const TEXT: &str = "text/plain; charset=utf-8";
const JSON: &str = "application/json; charset=utf-8";

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Done<'a> {
   Started,
   Enabled(&'a str),
   Reloaded(&'a str),
   Disabled(&'a str),
   Installed(&'a str),
   Restored(&'a str),
   Uninstalled(&'a str),
   Pressed(&'a str),
   Button(ButtonSpot),
   Saved(&'a str),
   Cleared,
   Staff(bool),
}

pub fn answer_json(value: &impl Serialize) -> Reply {
   serde_json::to_vec_pretty(value).map_or_else(
      |error| err(FAILED, &error.to_string()),
      |json| (OK, JSON, json),
   )
}

#[must_use]
pub fn err(status: &'static str, message: &str) -> Reply {
   (status, TEXT, message.into())
}
