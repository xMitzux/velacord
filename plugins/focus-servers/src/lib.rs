use std::collections::BTreeSet;

use velacord_sdk::{
   Spot,
   Tree,
   app,
   commands,
   commands::{
      Call,
      Slash,
   },
   lists,
   lists::{
      RuleSet,
      Which,
   },
   past,
   screen,
   screen::Shown,
   store,
   view,
};

const STORED: &str = "focusAll";
const MOST_HIDDEN: usize = 2000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Command,
   Shortcut,
}

velacord_sdk::options! {
   servers = servers,
      "Servers to keep",
      "These stay in your server list while focus is on, every other server is hidden";

   shortcut = switch(on),
      "Turn focus on or off with Ctrl+Alt+F",
      "Works while you're in Discord, just like /focus";
}

#[derive(Default)]
struct State {
   keep:      BTreeSet<u64>,
   all:       Option<BTreeSet<u64>>,
   published: Vec<u64>,
   rules:     Option<RuleSet>,
}

velacord_sdk::memory! {
   KEYS: Option<Shown>;
   STATE: State;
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
   let list = Tree::parse(&store::read(STORED)?)?;
   Some(
      list
         .items()
         .iter()
         .filter_map(|id| id.as_id().or_else(|| id.as_text()?.parse().ok()))
         .collect(),
   )
}

fn store(all: Option<&BTreeSet<u64>>) -> bool {
   let Some(all) = all else {
      store::forget(STORED);
      return true;
   };
   let list = all
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   match store::write(STORED, &format!("[{list}]")) {
      Ok(()) => true,
      Err(err) => {
         app::warn(&format!("focus-servers: saving: {}", err.name()));
         false
      },
   }
}

fn publish() -> bool {
   STATE.with_borrow_mut(|state| {
      let wanted = state
         .all
         .as_ref()
         .map(|all| to_hide(all, &state.keep))
         .unwrap_or_default();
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
            app::warn(&format!("focus-servers: hiding: {}", err.name()));
            false
         },
      }
   })
}

async fn all_servers() -> Option<BTreeSet<u64>> {
   match past::ask("SELECT k FROM guilds".to_owned(), Vec::new()).await {
      Ok(rows) => Some(rows.rows.iter().filter_map(|row| row.id(0)).collect()),
      Err(err) => {
         app::warn(&format!("focus-servers: reading servers: {err}"));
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
      screen::toast("Pick the servers to keep in the plugin settings first");
      return;
   }
   let Some(all) = all_servers().await.filter(|all| !all.is_empty()) else {
      screen::toast("Couldn't read your server list, please try again");
      return;
   };
   let shown = STATE.with_borrow(|state| all.intersection(&state.keep).count());
   if shown == 0 {
      screen::toast("None of the servers to keep are in your server list");
      return;
   }
   if !store(Some(&all)) {
      screen::toast("Couldn't turn focus on, please try again");
      return;
   }
   STATE.with_borrow_mut(|state| state.all = Some(all));
   if publish() {
      screen::toast(&format!("Focus on: showing {}", servers_word(shown)));
   } else {
      screen::toast("Couldn't change the server list, please try again");
   }
}

fn switch_off() {
   STATE.with_borrow_mut(|state| state.all = None);
   store(None);
   if publish() {
      screen::toast("Focus off");
   } else {
      screen::toast("Couldn't bring your servers back, please try again");
   }
}

async fn toggle() {
   if STATE.with_borrow(|state| state.rules.is_none()) {
      screen::toast("This Discord version can't hide servers");
      return;
   }
   if STATE.with_borrow(|state| state.all.is_some()) {
      switch_off();
   } else {
      switch_on().await;
   }
}

struct FocusServers;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "A focus mode that hides every server except the ones you keep, with /focus or Ctrl+Alt+F",
   version: "1.0.1",
   warning: "While focus is on, saves the IDs of your servers on this PC so they can come back",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for FocusServers {
   async fn start() -> Result<(), String> {
      let options = Options::load();
      let rules = if lists::powers(Which::Servers).hide {
         Some(lists::rules(Which::Servers).map_err(|err| err.name().to_owned())?)
      } else {
         app::note("focus-servers: this Discord build cannot hide servers");
         None
      };
      Slash::new("focus", "Turn focus mode on or off").offer(Hook::Command);
      STATE.with_borrow_mut(|state| {
         state.keep = ids_in(&options.servers);
         state.all = load_stored();
         state.rules = rules;
      });
      publish();
      screen::hold_shortcut(&KEYS, options.shortcut, Hook::Shortcut, "Ctrl+Alt+F");
      Ok(())
   }

   async fn run(_tag: Hook, _call: Call) -> commands::Answer {
      toggle().await;
      commands::Answer::Nothing
   }

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      if tag == Hook::Shortcut && matches!(event, view::Touch::Pressed) {
         toggle().await;
      }
   }

   async fn changed(key: OptionsKey, options: Options) {
      match key {
         OptionsKey::Shortcut => {
            screen::hold_shortcut(&KEYS, options.shortcut, Hook::Shortcut, "Ctrl+Alt+F")
         },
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
