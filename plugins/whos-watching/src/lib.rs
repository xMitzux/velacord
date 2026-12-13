use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
   },
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   ui::{
      Panel,
      UserPanel,
      add_user_panel,
      toast,
   },
};
use velacord_sdk::Event;

const STREAM_CREATE: &str = "STREAM_CREATE";
const STREAM_UPDATE: &str = "STREAM_UPDATE";
const STREAM_DELETE: &str = "STREAM_DELETE";
const SHOWN_NAMES: usize = 8;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "show_panel",
      title = "Viewer panel",
      description = "Show who is watching above your account while you stream",
      default = true
   )]
   show_panel: bool,
   #[setting(
      key = "toasts",
      title = "Tell me when someone joins or leaves",
      description = "Show a short message when someone starts or stops watching your stream",
      default = true
   )]
   toasts:     bool,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Subscription>,
   panel:   Option<UserPanel>,
   streams: HashMap<String, BTreeSet<u64>>,
   names:   HashMap<u64, String>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn streamer(key: &str) -> Option<u64> {
   key.rsplit(':').next()?.parse().ok()
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn learn_names(ids: &BTreeSet<u64>) {
   let missing = STATE.with_borrow(|state| {
      ids.iter()
         .copied()
         .filter(|id| !state.names.contains_key(id))
         .collect::<Vec<_>>()
   });
   if missing.is_empty() {
      return;
   }
   let marks = vec!["?"; missing.len()].join(",");
   let query = format!(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k IN ({marks})"
   );
   let keys = missing.iter().map(|id| format!("{id:020}")).collect();
   let rows = match sql(query, keys).await {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Warn, &format!("reading viewer names: {err}"));
         return;
      },
   };
   let found = rows
      .rows
      .iter()
      .filter_map(|row| {
         let id = cell_text(row.first())?.parse::<u64>().ok()?;
         let name = cell_text(row.get(1))
            .filter(|name| !name.is_empty())
            .or_else(|| cell_text(row.get(2)).filter(|name| !name.is_empty()))?;
         Some((id, name))
      })
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.names.extend(found));
}

fn name_of(state: &State, id: u64) -> String {
   state
      .names
      .get(&id)
      .cloned()
      .unwrap_or_else(|| "Someone".to_owned())
}

fn viewers(state: &State) -> BTreeSet<u64> {
   let me = current_user();
   state
      .streams
      .values()
      .flatten()
      .copied()
      .filter(|id| Some(*id) != me)
      .collect()
}

fn draw(state: &State) {
   let Some(panel) = &state.panel else {
      return;
   };
   if state.streams.is_empty() {
      panel.update(None);
      return;
   }
   let watching = viewers(state);
   let names = watching
      .iter()
      .map(|id| name_of(state, *id))
      .collect::<Vec<_>>();
   let title = match names.len() {
      0 => "No one is watching your stream".to_owned(),
      1 => "1 person is watching your stream".to_owned(),
      count => format!("{count} people are watching your stream"),
   };
   let shown = names.iter().take(SHOWN_NAMES).cloned().collect::<Vec<_>>().join(", ");
   let subtitle = match names.len().checked_sub(SHOWN_NAMES) {
      Some(hidden) if hidden > 0 => format!("{shown} and {hidden} more"),
      _ => shown,
   };
   panel.update(Some(&Panel {
      image:    None,
      title,
      subtitle,
      progress: None,
      buttons:  Vec::new(),
   }));
}

fn ids(json: &Value) -> BTreeSet<u64> {
   json
      .get("viewer_ids")
      .map(|list| {
         list
            .items()
            .into_iter()
            .filter_map(|id| id.unsigned())
            .collect()
      })
      .unwrap_or_default()
}

fn announce(state: &State, before: &BTreeSet<u64>, after: &BTreeSet<u64>) {
   if !Options::load().toasts {
      return;
   }
   let joined = after.difference(before).collect::<Vec<_>>();
   let left = before.difference(after).collect::<Vec<_>>();
   match joined.as_slice() {
      [] => {},
      [one] => toast(&format!("{} started watching your stream", name_of(state, **one))),
      many => toast(&format!("{} people started watching your stream", many.len())),
   }
   match left.as_slice() {
      [] => {},
      [one] => toast(&format!("{} stopped watching your stream", name_of(state, **one))),
      many => toast(&format!("{} people stopped watching your stream", many.len())),
   }
}

fn mount_panel(state: &mut State, show: bool) {
   if !show {
      state.panel = None;
      return;
   }
   if state.panel.is_none() {
      match add_user_panel(None) {
         Ok(panel) => state.panel = Some(panel),
         Err(err) => write(Level::Info, &format!("no viewer panel: {}", err.name())),
      }
   }
   draw(state);
}

struct WhosWatching;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [gateway],
   description: "Lists who is watching your stream right now and tells you when someone starts or stops",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for WhosWatching {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for event in [STREAM_CREATE, STREAM_UPDATE, STREAM_DELETE] {
         match subscribe(0, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Warn, &format!("{event} is not tracked: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord build doesn't share who is watching streams".to_owned());
      }
      if let Ok(ready) = subscribe(0, Event::Ready.name(), all) {
         hooks.push(ready);
      }
      let show = Options::load().show_panel;
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         mount_panel(state, show);
      });
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| mount_panel(state, options.show_panel));
   }

   async fn account_switched(_user: u64) {
      STATE.with_borrow_mut(|state| {
         state.streams.clear();
         draw(state);
      });
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      let event = payload.event();
      if event == Event::Ready.name() {
         STATE.with_borrow_mut(|state| {
            state.streams.clear();
            draw(state);
         });
         return;
      }
      let Some(key) = json.get("stream_key").and_then(|key| key.text()) else {
         return;
      };
      if current_user().is_none() || streamer(&key) != current_user() {
         return;
      }
      if event == STREAM_DELETE {
         STATE.with_borrow_mut(|state| {
            state.streams.remove(&key);
            draw(state);
         });
         return;
      }
      let now_watching = ids(&json);
      learn_names(&now_watching).await;
      STATE.with_borrow_mut(|state| {
         let before = viewers(state);
         state.streams.insert(key, now_watching);
         let after = viewers(state);
         announce(state, &before, &after);
         draw(state);
      });
   }
}
