use std::collections::{
   BTreeMap,
   BTreeSet,
};

use velacord_sdk::{
   Hold,
   Tree,
   app,
   clock,
   data::Kind,
   events,
   events::{
      Heard,
      Only,
   },
   lists,
   lists::{
      RuleSet,
      Which,
   },
   past,
   screen,
   store,
};

const RELOAD_EVERY_MS: u32 = 300_000;
const MOST_HIDDEN: usize = 2_000;
const SETTINGS_CHANGED: &str = "USER_GUILD_SETTINGS_UPDATE";
const TOLD_UNSUPPORTED: &str = "toldUnsupported";
const UNSUPPORTED: &str = "Hiding servers is not supported in this Discord version";

velacord_sdk::options! {
   keep = servers,
      "Always show these servers",
      "Muted servers in this list stay in your server list";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Reload,
   SettingsChanged,
}

#[derive(Default)]
struct State {
   muted:  BTreeMap<u64, Option<u64>>,
   keep:   BTreeSet<u64>,
   rules:  Option<RuleSet>,
   hidden: Option<Vec<u64>>,
}

velacord_sdk::memory! {
   STATE: State;
   ROUND: Cell<u64>;
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}

fn muted_until(settings: &Tree) -> Option<Option<u64>> {
   if settings.truth("muted") != Some(true) {
      return None;
   }
   let Some(end) = settings
      .at("mute_config")
      .and_then(|config| config.at("end_time"))
      .filter(|end| end.sort() != Kind::Nothing)
   else {
      return Some(None);
   };
   Some(Some(clock::read(&end.as_text()?)?))
}

async fn muted_servers() -> Option<BTreeMap<u64, Option<u64>>> {
   let rows = match past::ask(
      "SELECT CAST(v AS TEXT) FROM user_guild_settings".to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         app::warn(&format!("reading server settings: {err}"));
         return None;
      },
   };
   Some(
      rows
         .rows
         .iter()
         .filter_map(|row| row.tree(0))
         .filter_map(|settings| {
            let server = settings.guild()?;
            Some((server, muted_until(&settings)?))
         })
         .collect(),
   )
}

fn wanted(state: &State) -> Vec<u64> {
   let at = app::clock();
   state
      .muted
      .iter()
      .filter(|(server, ends)| !state.keep.contains(server) && ends.is_none_or(|end| end > at))
      .map(|(server, _)| *server)
      .take(MOST_HIDDEN)
      .collect()
}

fn apply() -> Option<usize> {
   STATE.with_borrow_mut(|state| {
      let rules = state.rules.as_ref()?;
      let ids = wanted(state);
      if state.hidden.as_ref() == Some(&ids) {
         return Some(ids.len());
      }
      match rules.hide(&ids) {
         Ok(()) => {
            let count = ids.len();
            state.hidden = Some(ids);
            Some(count)
         },
         Err(err) => {
            app::warn(&format!("hiding muted servers: {}", err.name()));
            None
         },
      }
   })
}

async fn reload() {
   let Some(muted) = muted_servers().await else {
      return;
   };
   STATE.with_borrow_mut(|state| state.muted = muted);
   apply();
}

fn settings_changed(payload: &Heard) {
   let json = payload;
   let Some(server) = json.guild() else {
      return;
   };
   let until = muted_until(&json);
   STATE.with_borrow_mut(|state| {
      match until {
         Some(ends) => state.muted.insert(server, ends),
         None => state.muted.remove(&server),
      };
   });
   apply();
}

fn tell_unsupported_once() {
   let version = app::version();
   let told = store::load::<Tree>(TOLD_UNSUPPORTED).and_then(|told| told.as_text());
   if told.as_deref() == Some(version.as_str()) {
      return;
   }
   screen::toast(UNSUPPORTED);
   if let Err(err) = store::write(TOLD_UNSUPPORTED, &format!("\"{version}\"")) {
      app::warn(&format!("remembering the notice: {}", err.name()));
   }
}

fn plural(count: usize) -> String {
   match count {
      0 => "No muted servers to hide".to_owned(),
      1 => "Hiding 1 muted server".to_owned(),
      count => format!("Hiding {count} muted servers"),
   }
}

struct HideMutedServers;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   tags: Hook,
   description: "Hides the servers you muted from your server list",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for HideMutedServers {
   async fn start() -> Result<(), String> {
      if !lists::powers(Which::Servers).hide {
         app::note("this Discord build cannot hide servers");
         tell_unsupported_once();
         return Ok(());
      }
      let list_rules = lists::rules(Which::Servers).map_err(|err| err.name().to_owned())?;
      let all = Only::ALL;
      events::listen(Hook::SettingsChanged, SETTINGS_CHANGED, all)
         .offer(&format!("no {SETTINGS_CHANGED} events"));
      let keep = ids_in(&Options::load().keep);
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.keep = keep;
         state.hidden = None;
      });
      let round = ROUND.get() + 1;
      ROUND.set(round);
      app::later(Hook::Reload, round);
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      if tag != Hook::Reload {
         return;
      }
      while ROUND.get() == id {
         reload().await;
         app::sleep(RELOAD_EVERY_MS).await;
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      let ready = STATE.with_borrow_mut(|state| {
         state.keep = ids_in(&options.keep);
         state.rules.is_some()
      });
      if !ready {
         screen::toast(UNSUPPORTED);
         return;
      }
      if let Some(muted) = muted_servers().await {
         STATE.with_borrow_mut(|state| state.muted = muted);
      }
      match apply() {
         Some(count) => screen::toast(&plural(count)),
         None => screen::toast("Discord did not let Velacord change the server list"),
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::SettingsChanged {
         settings_changed(payload);
      }
   }
}
