mod clock;
mod proto;
use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Tree,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   data::Kind,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   screen::{
      self,
      Shown,
   },
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

const PLUGIN: &str = "visibility-log";
const LOG_KEY: &str = "log";
const ALIVE_KEY: &str = "alive";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const CLEAR: u32 = 3;
const READY: u32 = 4;
const PROTO: u32 = 5;
const SESSIONS: u32 = 6;
const HEARTBEAT: u32 = 7;
const STATUS_FIELD: u64 = 11;
const HEARTBEAT_MS: u32 = 300_000;
const GAP_MS: u64 = 600_000;
const DAY_MS: u64 = 86_400_000;
const KEEP_MS: u64 = 60 * DAY_MS;
const MOST_KEPT: usize = 3000;
const RECENT_SHOWN: usize = 40;
const STATUSES: [&str; 4] = ["online", "idle", "dnd", "invisible"];

#[derive(Default)]
struct State {
   log:     Vec<(String, u64)>,
   alive:   u64,
   hooks:   Vec<Listener>,
   command: Option<Command>,
   page:    Option<(Shown, Node)>,
   beating: bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn label(status: &str) -> &'static str {
   match status {
      "online" => "Online",
      "idle" => "Idle",
      "dnd" => "Do not disturb",
      "invisible" => "Invisible",
      _ => "Discord closed",
   }
}

fn color(status: &str) -> u32 {
   match status {
      "online" => 0xFF23_A55A,
      "idle" => 0xFFF0_B232,
      "dnd" => 0xFFF2_3F43,
      "invisible" => 0xFF80_848E,
      _ => 0xFF4E_5058,
   }
}

fn load() -> Vec<(String, u64)> {
   let Some(list) = store::load::<Tree>(LOG_KEY) else {
      return Vec::new();
   };
   list
      .items()
      .iter()
      .filter_map(|item| {
         let pair = item.items();
         Some((pair.first()?.as_text()?, pair.get(1)?.as_id()?))
      })
      .collect()
}

fn save(log: &[(String, u64)]) {
   let items = log
      .iter()
      .map(|(status, at)| format!("[\"{status}\",{at}]"))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = store::write(LOG_KEY, &format!("[{items}]")) {
      app::warn(&format!("{PLUGIN}: saving: {err:?}"));
   }
}

fn save_alive(at: u64) {
   if let Err(err) = store::write(ALIVE_KEY, &at.to_string()) {
      app::warn(&format!("{PLUGIN}: saving: {err:?}"));
   }
}

fn record(status: &str) {
   if !STATUSES.contains(&status) {
      return;
   }
   let at = app::clock();
   let changed = STATE.with_borrow_mut(|state| {
      if state.log.last().is_some_and(|(last, _)| last == status) {
         return false;
      }
      state.log.push((status.to_owned(), at));
      let cutoff = at.saturating_sub(KEEP_MS);
      state.log.retain(|(_, when)| *when >= cutoff);
      if state.log.len() > MOST_KEPT {
         let extra = state.log.len() - MOST_KEPT;
         state.log.drain(..extra);
      }
      save(&state.log);
      true
   });
   if changed {
      STATE.with_borrow_mut(|state| state.alive = at);
      save_alive(at);
   }
}

fn status_in_proto(text: &str) -> Option<Option<String>> {
   let bytes = proto::decode_base64(text)?;
   let Some(settings) = proto::message(&bytes, STATUS_FIELD) else {
      return Some(None);
   };
   Some(proto::wrapped_text(settings, 1).filter(|status| !status.is_empty()))
}

fn learn(tag: u32, json: &Tree) {
   match tag {
      READY => {
         let found = json
            .text("user_settings_proto")
            .and_then(|proto| status_in_proto(&proto));
         if let Some(found) = found {
            record(&found.unwrap_or_else(|| "online".to_owned()));
         }
      },
      PROTO => {
         let Some(settings) = json.at("settings") else {
            return;
         };
         if settings.id("type") != Some(1) {
            return;
         }
         let partial = json.truth("partial").unwrap_or(false);
         let found = settings
            .text("proto")
            .and_then(|proto| status_in_proto(&proto));
         match found {
            Some(Some(status)) => record(&status),
            Some(None) if !partial => record("online"),
            _ => {},
         }
      },
      SESSIONS => {
         if json.sort() != Kind::List {
            return;
         }
         let status = json
            .items()
            .iter()
            .find(|session| session.text("session_id").as_deref() == Some("all"))
            .and_then(|session| session.text("status"));
         if let Some(status) = status
            && STATE.with_borrow(|state| state.log.last().is_none_or(|(last, _)| last == "closed"))
         {
            record(&status);
         }
      },
      _ => {},
   }
}

fn totals(log: &[(String, u64)], from: u64, until: u64) -> [u64; 4] {
   let mut sums = [0u64; 4];
   for (index, (status, start)) in log.iter().enumerate() {
      let end = log.get(index + 1).map_or(until, |(_, next)| *next);
      let start = (*start).max(from);
      let end = end.min(until);
      if end <= start {
         continue;
      }
      if let Some(slot) = STATUSES.iter().position(|known| known == status) {
         sums[slot] += end - start;
      }
   }
   sums
}

fn duration(ms: u64) -> String {
   let minutes = ms / 60_000;
   if minutes < 60 {
      return format!("{minutes} min");
   }
   format!("{} h {:02} min", minutes / 60, minutes % 60)
}

fn build(log: &[(String, u64)]) -> Option<Node> {
   let at = app::clock();
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   if let Some((status, since)) = log.last() {
      build::add(
         &column,
         build::text(
            &format!(
               "Right now: {} since {}",
               label(status),
               clock::short(*since)
            ),
            Lettering::Normal,
         ),
      );
   }
   let today = totals(log, clock::day_start(at), at);
   let week = totals(log, at.saturating_sub(7 * DAY_MS), at);
   for (title, sums) in [("Today", today), ("Last 7 days", week)] {
      let card = build::card(Some(title), None)?;
      let mut any = false;
      for (slot, status) in STATUSES.iter().enumerate() {
         if sums[slot] == 0 {
            continue;
         }
         any = true;
         let line = build::row(0, Gap::Small)?;
         build::add(
            &line,
            build::colored("\u{25cf}", Lettering::Label, color(status)),
         );
         build::add(&line, build::text(label(status), Lettering::Normal));
         build::add(&line, build::text(&duration(sums[slot]), Lettering::Quiet));
         card.put(&line, None);
      }
      if !any {
         build::add(&card, build::text("Nothing counted yet.", Lettering::Quiet));
      }
      column.put(&card, None);
   }
   let recent = build::card(Some("Recent changes"), None)?;
   for index in (0..log.len()).rev().take(RECENT_SHOWN) {
      let (status, when) = &log[index];
      let line = match index.checked_sub(1).and_then(|before| log.get(before)) {
         Some((before, _)) => {
            format!(
               "{} · {} → {}",
               clock::short(*when),
               label(before),
               label(status)
            )
         },
         None => format!("{} · {}", clock::short(*when), label(status)),
      };
      build::add(
         &recent,
         build::colored(&line, Lettering::Normal, color(status)),
      );
   }
   column.put(&recent, None);
   build::add(
      &column,
      build::text(
         "Counted on this device while Discord is open. Time while Discord was closed shows as Discord closed.",
         Lettering::Quiet,
      ),
   );
   let actions = build::row(0, Gap::Small)?;
   build::add(
      &actions,
      build::button(CLEAR, "Clear the log", ButtonLook::Danger),
   );
   column.put(&actions, None);
   body.put(&column, None);
   root.put(&body, None);
   Some(root)
}

fn open() {
   let log = STATE.with_borrow_mut(|state| {
      state.page = None;
      state.log.clone()
   });
   if log.is_empty() {
      screen::toast("Nothing logged yet. Your status is recorded from now on");
      return;
   }
   let Some(root) = build(&log) else {
      screen::toast("The log could not be opened");
      return;
   };
   match screen::open_page("Your visibility", &root) {
      Ok(mounted) => STATE.with_borrow_mut(|state| state.page = Some((mounted, root))),
      Err(err) => {
         app::warn(&format!("{PLUGIN}: page: {}", err.name()));
         screen::toast("The log could not be opened");
      },
   }
}

struct VisibilityLog;

#[velacord_sdk::plugin(
   description: "Keeps a log of when you were online, idle, on do not disturb or invisible, with daily totals, shown with /visibility",
   warning: "Saves when you were online, idle or invisible, on this PC",
   version: "1.0.3",
   author: "Velacord",
)]
impl Plugin for VisibilityLog {
   async fn start() -> Result<(), String> {
      let mut log = load();
      let alive = store::read(ALIVE_KEY)
         .and_then(|text| text.trim().parse::<u64>().ok())
         .unwrap_or(0);
      let at = app::clock();
      if alive > 0
         && at.saturating_sub(alive) > GAP_MS
         && log
            .last()
            .is_some_and(|(status, when)| status != "closed" && *when <= alive)
      {
         log.push(("closed".to_owned(), alive));
         save(&log);
      }
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (tag, event) in [
         (READY, events::Event::Ready.name()),
         (PROTO, events::Event::UserSettingsProtoUpdate.name()),
         (SESSIONS, "SESSIONS_REPLACE"),
      ] {
         match events::listen(tag, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("{PLUGIN}: no {event}: {err:?}")),
         }
      }
      let command = commands::add(
         COMMAND,
         "visibility",
         "Show when you were online, idle or invisible",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /visibility command: {}", err.name()))?;
      let start = STATE.with_borrow_mut(|state| {
         state.log = log;
         state.alive = alive;
         state.hooks = hooks;
         state.command = Some(command);
         !std::mem::replace(&mut state.beating, true)
      });
      if start {
         app::later(HEARTBEAT, 0);
      }
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      learn(tag, payload);
   }

   async fn later(tag: u32, _id: u64) {
      if tag != HEARTBEAT {
         return;
      }
      loop {
         let at = app::clock();
         let known = STATE.with_borrow_mut(|state| {
            state.alive = at;
            !state.log.is_empty()
         });
         if known {
            save_alive(at);
         }
         app::sleep(HEARTBEAT_MS).await;
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open();
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => STATE.with_borrow_mut(|state| state.page = None),
         (CLEAR, Touch::Pressed) => {
            let current = STATE.with_borrow_mut(|state| {
               let current = state
                  .log
                  .last()
                  .cloned()
                  .filter(|(status, _)| status != "closed");
               state.log.clear();
               state.page = None;
               current
            });
            if let Some((status, _)) = current {
               STATE.with_borrow_mut(|state| state.log.push((status, app::clock())));
            }
            STATE.with_borrow(|state| save(&state.log));
            screen::toast("Log cleared");
         },
         _ => {},
      }
   }
}
