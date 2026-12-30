use serde::{
   Deserialize,
   Serialize,
   de::DeserializeOwned,
};

use super::{
   BAD_REQUEST,
   CONFLICT,
   Done,
   FAILED,
   NOT_FOUND,
   OK,
   Reply,
   Request,
   TEXT,
   UNPROCESSABLE,
   answer_json,
   empty_events,
   enabled,
   err,
   events,
   shown::Shown,
   undo_percent,
};
use crate::{
   ButtonSpot,
   Chosen,
   Error,
   PluginFacts,
   SwitchTrouble,
   Uninstalled,
   installer,
   traffic,
   update::{
      self,
      Catalog,
      CatalogPlugin,
   },
};

const ENDPOINTS: [&str; 16] = [
   "GET /status",
   "GET /plugins",
   "POST /plugins/reload-all",
   "PUT|DELETE /plugins/<name>",
   "POST /plugins/<name>/{reload,enable,disable,setting,press}",
   "GET|POST /plugins/<name>/buttons",
   "GET /catalog",
   "POST /catalog/{refresh,install}",
   "GET /update",
   "POST /update/{check,apply}",
   "GET /logs",
   "GET /events[?match=&limit=]",
   "GET /http[/<id>]",
   "POST /clear",
   "POST /debug/staff",
   "GET /favicon.ico",
];

pub(super) fn reply(request: &Request) -> Reply {
   let platform = crate::platform();
   if let Some(reply) = platform.and_then(|platform| platform.route(request)) {
      return reply;
   }
   let found = match &*request.method {
      "GET" => look(request),
      "POST" => act(request),
      _ => None,
   };
   found.or_else(|| about_plugin(request)).unwrap_or_else(|| {
      let more = platform.map_or("", |platform| platform.routes());
      let help = format!("endpoints: {}{more}", ENDPOINTS.join(", "));
      err(NOT_FOUND, &help)
   })
}

fn look(request: &Request) -> Option<Reply> {
   Some(match &*request.path {
      "/" | "/status" => status(),
      "/plugins" => answer_json(&Shown(&*crate::plugins())),
      "/catalog" => catalog(),
      "/update" => state_of_update(),
      "/logs" => (OK, TEXT, logs().into_bytes()),
      "/events" => events::recent(&request.query),
      "/http" => traffic::list(),
      "/favicon.ico" => ("204 No Content", "image/x-icon", Vec::new()),
      path => traffic::entry(path.strip_prefix("/http/")?),
   })
}

fn act(request: &Request) -> Option<Reply> {
   let body = &*request.body;
   let done = match &*request.path {
      "/plugins/reload-all" => {
         crate::load_all_again();
         crate::redraw_settings();
         Done::Started
      },
      "/catalog/refresh" => {
         update::refresh_catalog();
         Done::Started
      },
      "/update/check" => {
         update::look_right_now();
         Done::Started
      },
      "/update/apply" => {
         update::apply();
         Done::Started
      },
      "/clear" => {
         empty_events();
         traffic::clear();
         Done::Cleared
      },
      "/debug/staff" => {
         crate::allow_staff(
            ["1", "true", "on"]
               .map(str::as_bytes)
               .contains(&body.trim_ascii()),
         );
         crate::redraw_settings();
         Done::Staff(crate::is_staff_allowed())
      },
      "/catalog/install" => return Some(either(install_by_name(body))),
      _ => return None,
   };
   Some(answer_json(&done))
}

fn either(answer: Result<Reply, Reply>) -> Reply {
   answer.unwrap_or_else(|refused| refused)
}

fn sent<T: DeserializeOwned>(body: &[u8], expected: &str) -> Result<T, Reply> {
   serde_json::from_slice(body)
      .map_err(|_| err(BAD_REQUEST, &format!("the body has to be JSON, {expected}")))
}

fn status() -> Reply {
   #[derive(Serialize)]
   struct Status<'a> {
      version:      &'a str,
      staff:        bool,
      remote_shell: bool,
      plugins:      Shown<'a, [PluginFacts]>,
   }

   answer_json(&Status {
      version:      update::VERSION,
      staff:        crate::is_staff_allowed(),
      remote_shell: enabled(),
      plugins:      Shown(&crate::plugins()),
   })
}

fn logs() -> String {
   let newest_first = crate::console::lines().into_iter().rev();
   let lines = newest_first.map(|line| format!("{} [{}] {}", line.time, line.level, line.text));
   lines.collect::<Vec<_>>().join("\n")
}

fn state_of_update() -> Reply {
   #[derive(Serialize)]
   struct State {
      found:   Option<Found>,
      busy:    bool,
      status:  Option<String>,
      version: &'static str,
   }

   #[derive(Serialize)]
   struct Found {
      loader:  Option<String>,
      plugins: Vec<String>,
   }

   let found = update::found().map(|found| {
      Found {
         loader:  found.loader,
         plugins: found.plugins,
      }
   });
   answer_json(&State {
      version: update::VERSION,
      busy: update::busy(),
      status: update::status(),
      found,
   })
}

fn catalog() -> Reply {
   #[derive(Serialize)]
   #[serde(tag = "state", rename_all = "lowercase")]
   enum Known {
      Unasked,
      Loading,
      Loaded { plugins: Vec<CatalogPlugin> },
      Failed { error: String },
   }

   answer_json(&match update::catalog() {
      Catalog::Unasked => {
         update::bring_catalog();
         Known::Unasked
      },
      Catalog::Loading => Known::Loading,
      Catalog::Loaded(plugins) => Known::Loaded { plugins },
      Catalog::Failed(error) => Known::Failed { error },
   })
}

fn install_by_name(body: &[u8]) -> Result<Reply, Reply> {
   #[derive(Deserialize)]
   struct Wanted {
      name: Option<String>,
      url:  Option<String>,
   }

   let installed = match sent(body, "that has a name or a url")? {
      Wanted {
         name: Some(name), ..
      } => update::install_by_name(&name),
      Wanted { url: Some(url), .. } => crate::install(&url),
      Wanted { .. } => return Err(err(BAD_REQUEST, "send a name or a url, only one of them")),
   };
   let installed = installed.map_err(|error| err(BAD_REQUEST, &error.to_string()))?;
   crate::redraw_settings();
   Ok(answer_json(&Done::Installed(&installed.name)))
}

fn about_plugin(request: &Request) -> Option<Reply> {
   let rest = request.path.strip_prefix("/plugins/")?;
   let (name, action) = match rest.split_once('/') {
      Some((name, action)) => (name, Some(action)),
      None => (rest, None),
   };
   let name = &*undo_percent(name);
   let fits = |letter: u8| letter.is_ascii_alphanumeric() || b"-_".contains(&letter);
   if name.is_empty() || !name.bytes().all(fits) {
      return Some(err(BAD_REQUEST, "no plugin can have this name"));
   }
   let body = &*request.body;
   Some(either(match (&*request.method, action) {
      ("PUT" | "POST", None) => save(name, body),
      ("DELETE", None) => remove(name),
      ("GET", Some("buttons")) => Ok(answer_json(&crate::wasm_slots(name))),
      ("POST", Some(action)) => act_on_plugin(name, action, body),
      _ => Err(unknown()),
   }))
}

fn unknown() -> Reply {
   err(NOT_FOUND, "plugins have no such address")
}

fn save(name: &str, body: &[u8]) -> Result<Reply, Reply> {
   let checked = installer::check(name, body);
   let saved = checked.and_then(|()| crate::store_code(name, body.to_vec()));
   saved.map_err(|error| {
      let status = match error {
         Error::Refused { .. } | Error::Wasm(_) => UNPROCESSABLE,
         _ => FAILED,
      };
      err(status, &error.to_string())
   })?;
   crate::redraw_settings();
   Ok(answer_json(&Done::Installed(name)))
}

fn remove(name: &str) -> Result<Reply, Reply> {
   let removed = crate::uninstall(name).map_err(|error| err(FAILED, &error.to_string()))?;
   crate::redraw_settings();
   Ok(answer_json(&match removed {
      Uninstalled::Removed => Done::Uninstalled(name),
      Uninstalled::BackToBundled => Done::Restored(name),
   }))
}

fn act_on_plugin(name: &str, action: &str, body: &[u8]) -> Result<Reply, Reply> {
   #[derive(Deserialize)]
   struct Change {
      key:   String,
      value: Chosen,
   }
   #[derive(Deserialize)]
   struct Key {
      key: String,
   }
   #[derive(Deserialize)]
   struct Slot {
      slot: ButtonSpot,
   }

   match action {
      "enable" => switch(name, true)?,
      "disable" => switch(name, false)?,
      "reload" => crate::reload(name),
      "setting" => {
         let Change { key, value } = sent(body, "{key, value}")?;
         crate::set_setting(name, &key, value);
         crate::redraw_settings();
         return Ok(answer_json(&Done::Saved(&key)));
      },
      "press" => {
         let Key { key } = sent(body, "{key}")?;
         crate::press(name, &key);
         return Ok(answer_json(&Done::Pressed(&key)));
      },
      "buttons" => {
         let Slot { slot } = sent(body, "{slot}")?;
         if crate::wasm_slot_press(name, slot) {
            return Ok(answer_json(&Done::Button(slot)));
         }
         return Err(err(NOT_FOUND, "this plugin put no button there"));
      },
      _ => return Err(unknown()),
   }
   crate::redraw_settings();
   Ok(answer_json(&match action {
      "enable" => Done::Enabled(name),
      "disable" => Done::Disabled(name),
      _ => Done::Reloaded(name),
   }))
}

fn switch(name: &str, on: bool) -> Result<(), Reply> {
   crate::try_to_switch(name, on).map_err(|error| {
      let status = match error {
         SwitchTrouble::Missing => NOT_FOUND,
         SwitchTrouble::Unsupported => CONFLICT,
      };
      err(status, &error.to_string())
   })
}
