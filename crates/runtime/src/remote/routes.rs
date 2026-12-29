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
   clear_events,
   enabled,
   err,
   events,
   ok_json,
   percent_decode,
   shown::Shown,
};
use crate::{
   ButtonSpot,
   Chosen,
   Error,
   PluginInfo,
   ToggleError,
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
      "/plugins" => ok_json(&Shown(&*crate::plugins())),
      "/catalog" => catalog(),
      "/update" => update_state(),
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
         crate::reload_all();
         crate::refresh_settings();
         Done::Started
      },
      "/catalog/refresh" => {
         update::refresh_catalog();
         Done::Started
      },
      "/update/check" => {
         update::check_now();
         Done::Started
      },
      "/update/apply" => {
         update::apply();
         Done::Started
      },
      "/clear" => {
         clear_events();
         traffic::clear();
         Done::Cleared
      },
      "/debug/staff" => {
         crate::set_staff_enabled(
            ["1", "true", "on"]
               .map(str::as_bytes)
               .contains(&body.trim_ascii()),
         );
         crate::refresh_settings();
         Done::Staff(crate::staff_enabled())
      },
      "/catalog/install" => return Some(either(install_listed(body))),
      _ => return None,
   };
   Some(ok_json(&done))
}

fn either(answer: Result<Reply, Reply>) -> Reply {
   answer.unwrap_or_else(|refused| refused)
}

fn sent<T: DeserializeOwned>(body: &[u8], expected: &str) -> Result<T, Reply> {
   serde_json::from_slice(body).map_err(|_| err(BAD_REQUEST, &format!("expected JSON {expected}")))
}

fn status() -> Reply {
   #[derive(Serialize)]
   struct Status<'a> {
      version:      &'a str,
      staff:        bool,
      remote_shell: bool,
      plugins:      Shown<'a, [PluginInfo]>,
   }

   ok_json(&Status {
      version:      update::VERSION,
      staff:        crate::staff_enabled(),
      remote_shell: enabled(),
      plugins:      Shown(&crate::plugins()),
   })
}

fn logs() -> String {
   let newest_first = crate::console::lines().into_iter().rev();
   let lines = newest_first.map(|line| format!("{} [{}] {}", line.time, line.level, line.text));
   lines.collect::<Vec<_>>().join("\n")
}

fn update_state() -> Reply {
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
   ok_json(&State {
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

   ok_json(&match update::catalog() {
      Catalog::Unasked => {
         update::fetch_catalog();
         Known::Unasked
      },
      Catalog::Loading => Known::Loading,
      Catalog::Loaded(plugins) => Known::Loaded { plugins },
      Catalog::Failed(error) => Known::Failed { error },
   })
}

fn install_listed(body: &[u8]) -> Result<Reply, Reply> {
   #[derive(Deserialize)]
   struct Wanted {
      name: Option<String>,
      url:  Option<String>,
   }

   let installed = match sent(body, "with a name or a url")? {
      Wanted {
         name: Some(name), ..
      } => update::install_listed(&name),
      Wanted { url: Some(url), .. } => crate::install(&url),
      Wanted { .. } => return Err(err(BAD_REQUEST, "provide either name or url")),
   };
   let installed = installed.map_err(|error| err(BAD_REQUEST, &error.to_string()))?;
   crate::refresh_settings();
   Ok(ok_json(&Done::Installed(&installed.name)))
}

fn about_plugin(request: &Request) -> Option<Reply> {
   let rest = request.path.strip_prefix("/plugins/")?;
   let (name, action) = match rest.split_once('/') {
      Some((name, action)) => (name, Some(action)),
      None => (rest, None),
   };
   let name = &*percent_decode(name);
   let fits = |letter: u8| letter.is_ascii_alphanumeric() || b"-_".contains(&letter);
   if name.is_empty() || !name.bytes().all(fits) {
      return Some(err(BAD_REQUEST, "invalid plugin name"));
   }
   let body = &*request.body;
   Some(either(match (&*request.method, action) {
      ("PUT" | "POST", None) => save(name, body),
      ("DELETE", None) => remove(name),
      ("GET", Some("buttons")) => Ok(ok_json(&crate::wasm_slots(name))),
      ("POST", Some(action)) => act_on_plugin(name, action, body),
      _ => Err(unknown()),
   }))
}

fn unknown() -> Reply {
   err(NOT_FOUND, "unknown plugin route")
}

fn save(name: &str, body: &[u8]) -> Result<Reply, Reply> {
   let checked = installer::check(name, body);
   let saved = checked.and_then(|()| crate::save_wasm(name, body.to_vec()));
   saved.map_err(|error| {
      let status = match error {
         Error::NotAPlugin { .. } | Error::Wasm(_) => UNPROCESSABLE,
         _ => FAILED,
      };
      err(status, &error.to_string())
   })?;
   crate::refresh_settings();
   Ok(ok_json(&Done::Installed(name)))
}

fn remove(name: &str) -> Result<Reply, Reply> {
   let removed = crate::uninstall(name).map_err(|error| err(FAILED, &error.to_string()))?;
   crate::refresh_settings();
   Ok(ok_json(&match removed {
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
         crate::refresh_settings();
         return Ok(ok_json(&Done::Saved(&key)));
      },
      "press" => {
         let Key { key } = sent(body, "{key}")?;
         crate::press(name, &key);
         return Ok(ok_json(&Done::Pressed(&key)));
      },
      "buttons" => {
         let Slot { slot } = sent(body, "{slot}")?;
         if crate::wasm_slot_press(name, slot) {
            return Ok(ok_json(&Done::Button(slot)));
         }
         return Err(err(NOT_FOUND, "the plugin has no button in that slot"));
      },
      _ => return Err(unknown()),
   }
   crate::refresh_settings();
   Ok(ok_json(&match action {
      "enable" => Done::Enabled(name),
      "disable" => Done::Disabled(name),
      _ => Done::Reloaded(name),
   }))
}

fn switch(name: &str, on: bool) -> Result<(), Reply> {
   crate::try_set_enabled(name, on).map_err(|error| {
      let status = match error {
         ToggleError::Missing => NOT_FOUND,
         ToggleError::Unsupported => CONFLICT,
      };
      err(status, &error.to_string())
   })
}
