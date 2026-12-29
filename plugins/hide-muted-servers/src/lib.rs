use std::{
   cell::{
      Cell as Counter,
      RefCell,
   },
   collections::{
      BTreeMap,
      BTreeSet,
   },
};

use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   lists::{
      self,
      RuleSet,
      Which,
   },
   past::{
      self,
      Cell,
   },
   screen,
   store,
};

const RELOAD_EVERY_MS: u32 = 300_000;
const MOST_HIDDEN: usize = 2_000;
const SETTINGS_UPDATE: &str = "USER_GUILD_SETTINGS_UPDATE";
const TOLD_UNSUPPORTED: &str = "toldUnsupported";
const UNSUPPORTED: &str = "Hiding servers is not supported in this Discord version";

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "keep",
      title = "Always show these servers",
      about = "Muted servers in this list stay in your server list",
      usual = "",
      ids = "servers"
   )]
   keep: String,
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
   hooks:  Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static ROUND: Counter<u64> = const { Counter::new(0) };
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

fn id_of(value: &Tree) -> Option<u64> {
   value
      .as_text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.as_id())
}

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
   let before = usize::try_from(month - 1).unwrap_or(0);
   new_year(year) + month_lengths(year).iter().take(before).sum::<i64>() + day - 1
}

fn iso_millis(text: &str) -> Option<u64> {
   let number = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
   let days = days_from_civil(number(0, 4)?, number(5, 7)?, number(8, 10)?);
   let seconds = number(11, 13)? * 3600 + number(14, 16)? * 60 + number(17, 19)?;
   let zone = text
      .get(19..)?
      .trim_start_matches(|letter: char| letter == '.' || letter.is_ascii_digit());
   let offset = match zone.as_bytes().first() {
      Some(sign @ (b'+' | b'-')) => {
         let hours = zone.get(1..3)?.parse::<i64>().ok()?;
         let minutes = zone.get(4..6)?.parse::<i64>().ok()?;
         let size = hours * 3600 + minutes * 60;
         if *sign == b'-' { -size } else { size }
      },
      _ => 0,
   };
   u64::try_from((days * 86_400 + seconds - offset) * 1000).ok()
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
   Some(Some(iso_millis(&end.as_text()?)?))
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
         .filter_map(|row| Tree::parse(&cell_text(row.first())?))
         .filter_map(|settings| {
            let server = settings.at("guild_id").as_ref().and_then(id_of)?;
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
   let Some(server) = json.at("guild_id").as_ref().and_then(id_of) else {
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
      let hooks = events::listen(Hook::SettingsChanged, SETTINGS_UPDATE, all)
         .inspect_err(|err| app::note(&format!("no {SETTINGS_UPDATE} events: {err:?}")))
         .ok()
         .into_iter()
         .collect();
      let keep = ids_in(&Options::load().keep);
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.hooks = hooks;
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
