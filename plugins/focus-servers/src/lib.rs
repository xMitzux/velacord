use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   json::Value,
   lists::{
      Rules,
      SideList,
      abilities,
      rules_for,
   },
   log::{
      Level,
      write,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   types::Place,
   ui::{
      Mounted,
      Shortcut,
      add_shortcut,
      toast,
   },
};

const STORED: &str = "focusAll";
const MOST_HIDDEN: usize = 2000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Command,
   Shortcut,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "servers",
      title = "Servers to keep",
      description = "These stay in your server list while focus is on, every other server is hidden",
      default = "",
      ids = "servers"
   )]
   servers:  String,
   #[setting(
      key = "shortcut",
      title = "Turn focus on or off with Ctrl+Alt+F",
      description = "While Discord is focused. /focus works too",
      default = true
   )]
   shortcut: bool,
}

#[derive(Default)]
struct State {
   keep:      BTreeSet<u64>,
   all:       Option<BTreeSet<u64>>,
   published: Vec<u64>,
   rules:     Option<Rules>,
   command:   Option<Command>,
   shortcut:  Option<Mounted>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|c: char| c == ',' || c.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}

fn to_hide(all: &BTreeSet<u64>, keep: &BTreeSet<u64>) -> Vec<u64> {
   all.difference(keep).copied().take(MOST_HIDDEN).collect()
}

fn load_stored() -> Option<BTreeSet<u64>> {
   let list = Value::parse(&storage::get(STORED)?)?;
   Some(
      list
         .items()
         .iter()
         .filter_map(|id| id.unsigned().or_else(|| id.text()?.parse().ok()))
         .collect(),
   )
}

fn store(all: Option<&BTreeSet<u64>>) -> bool {
   let Some(all) = all else {
      storage::delete(STORED);
      return true;
   };
   let list = all.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(",");
   match storage::set(STORED, &format!("[{list}]")) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("focus-servers: saving: {}", err.name()));
         false
      },
   }
}

fn publish() -> bool {
   STATE.with_borrow_mut(|state| {
      let wanted = state.all.as_ref().map(|all| to_hide(all, &state.keep)).unwrap_or_default();
      if wanted == state.published {
         return true;
      }
      let Some(rules) = state.rules.as_ref() else {
         return false;
      };
      match rules.hide(&wanted) {
         Ok(()) => {
            state.published = wanted;
            true
         },
         Err(err) => {
            write(Level::Warn, &format!("focus-servers: hiding: {}", err.name()));
            false
         },
      }
   })
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Text(text) => text.trim().parse().ok(),
      Cell::Integer(number) => u64::try_from(*number).ok(),
      Cell::Blob(bytes) => std::str::from_utf8(bytes).ok()?.trim().parse().ok(),
      _ => None,
   }
}

async fn every_server() -> Option<BTreeSet<u64>> {
   match sql("SELECT k FROM guilds".to_owned(), Vec::new()).await {
      Ok(rows) => Some(rows.rows.iter().filter_map(|row| cell_id(row.first())).collect()),
      Err(err) => {
         write(Level::Warn, &format!("focus-servers: reading servers: {err}"));
         None
      },
   }
}

fn servers_word(count: usize) -> String {
   if count == 1 {
      "1 server".to_owned()
   } else {
      format!("{count} servers")
   }
}

async fn switch_on() {
   if STATE.with_borrow(|state| state.keep.is_empty()) {
      toast("Pick the servers to keep in the plugin settings first");
      return;
   }
   let Some(all) = every_server().await.filter(|all| !all.is_empty()) else {
      toast("Couldn't read your server list, please try again");
      return;
   };
   let shown = STATE.with_borrow(|state| all.intersection(&state.keep).count());
   if shown == 0 {
      toast("None of the servers to keep are in your server list");
      return;
   }
   if !store(Some(&all)) {
      toast("Couldn't turn focus on, please try again");
      return;
   }
   STATE.with_borrow_mut(|state| state.all = Some(all));
   if publish() {
      toast(&format!("Focus on: showing {}", servers_word(shown)));
   } else {
      toast("Couldn't change the server list, please try again");
   }
}

fn switch_off() {
   STATE.with_borrow_mut(|state| state.all = None);
   store(None);
   if publish() {
      toast("Focus off");
   } else {
      toast("Couldn't bring your servers back, please try again");
   }
}

async fn toggle() {
   if STATE.with_borrow(|state| state.rules.is_none()) {
      toast("This Discord version can't hide servers");
      return;
   }
   if STATE.with_borrow(|state| state.all.is_some()) {
      switch_off();
   } else {
      switch_on().await;
   }
}

fn sync_shortcut(on: bool) {
   if !on {
      STATE.with_borrow_mut(|state| state.shortcut = None);
      return;
   }
   if STATE.with_borrow(|state| state.shortcut.is_some()) {
      return;
   }
   let shortcut = Shortcut {
      key:   "f".to_owned(),
      ctrl:  true,
      shift: false,
      alt:   true,
   };
   match add_shortcut(Hook::Shortcut.into(), &shortcut) {
      Ok(held) => STATE.with_borrow_mut(|state| state.shortcut = Some(held)),
      Err(err) => write(Level::Info, &format!("focus-servers: no shortcut: {}", err.name())),
   }
}

struct FocusServers;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway],
   settings: Options,
   description: "A focus mode that hides every server except the ones you keep, with /focus or Ctrl+Alt+F",
   version: "1.0.1",
   warning: "While focus is on, saves the IDs of your servers on this PC so they can come back",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for FocusServers {
   async fn init() -> Result<(), String> {
      let options = Options::load();
      let rules = if abilities(SideList::Servers).hide {
         Some(rules_for(SideList::Servers).map_err(|err| err.name().to_owned())?)
      } else {
         write(Level::Info, "focus-servers: this Discord build cannot hide servers");
         None
      };
      let command = register(
         Hook::Command.into(),
         "focus",
         "Turn focus mode on or off",
         None,
      )
      .inspect_err(|err| write(Level::Info, &format!("focus-servers: no command: {}", err.name())))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.keep = ids_in(&options.servers);
         state.all = load_stored();
         state.rules = rules;
         state.command = command;
      });
      publish();
      sync_shortcut(options.shortcut);
      Ok(())
   }

   async fn command(_tag: Hook, _args: String, _place: Place) -> Outcome {
      toggle().await;
      Outcome::None
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      if tag == Hook::Shortcut && matches!(event, UiEvent::Press) {
         toggle().await;
      }
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      match key {
         OptionsKey::Shortcut => sync_shortcut(options.shortcut),
         OptionsKey::Servers => {
            STATE.with_borrow_mut(|state| state.keep = ids_in(&options.servers));
            publish();
         },
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn hides_everything_but_the_kept_servers() {
      let all = BTreeSet::from([1, 2, 3, 4]);
      let keep = BTreeSet::from([2, 9]);
      assert_eq!(to_hide(&all, &keep), vec![1, 3, 4]);
      assert_eq!(ids_in("1, 2\n3"), BTreeSet::from([1, 2, 3]));
      assert_eq!(servers_word(1), "1 server");
   }
}
