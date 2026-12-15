mod clock;
mod kit;
mod proto;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      defer,
      now,
      sleep,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   storage,
   types::Place,
   ui::{
      ButtonStyle,
      Mounted,
      Node,
      Space,
      TextStyle,
      open_page,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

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
   log:      Vec<(String, u64)>,
   alive:    u64,
   hooks:    Vec<Subscription>,
   command:  Option<Command>,
   page:     Option<(Mounted, Node)>,
   beating:  bool,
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
   let Some(list) = storage::get(LOG_KEY).and_then(|text| Value::parse(&text)) else {
      return Vec::new();
   };
   list
      .items()
      .iter()
      .filter_map(|item| {
         let pair = item.items();
         Some((pair.first()?.text()?, pair.get(1)?.unsigned()?))
      })
      .collect()
}

fn save(log: &[(String, u64)]) {
   let items = log
      .iter()
      .map(|(status, at)| format!("[\"{status}\",{at}]"))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = storage::set(LOG_KEY, &format!("[{items}]")) {
      write(Level::Warn, &format!("{PLUGIN}: saving: {err:?}"));
   }
}

fn save_alive(at: u64) {
   if let Err(err) = storage::set(ALIVE_KEY, &at.to_string()) {
      write(Level::Warn, &format!("{PLUGIN}: saving: {err:?}"));
   }
}

fn record(status: &str) {
   if !STATUSES.contains(&status) {
      return;
   }
   let at = now();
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

fn learn(tag: u32, json: &Value) {
   match tag {
      READY => {
         let found = json
            .get("user_settings_proto")
            .and_then(|proto| proto.text())
            .and_then(|proto| status_in_proto(&proto));
         if let Some(found) = found {
            record(&found.unwrap_or_else(|| "online".to_owned()));
         }
      },
      PROTO => {
         let Some(settings) = json.get("settings") else {
            return;
         };
         if settings.get("type").and_then(|kind| kind.unsigned()) != Some(1) {
            return;
         }
         let partial = json.get("partial").and_then(|flag| flag.boolean()).unwrap_or(false);
         let found = settings.get("proto").and_then(|proto| proto.text()).and_then(|proto| status_in_proto(&proto));
         match found {
            Some(Some(status)) => record(&status),
            Some(None) if !partial => record("online"),
            _ => {},
         }
      },
      SESSIONS => {
         if json.kind() != Kind::Array {
            return;
         }
         let status = json
            .items()
            .iter()
            .find(|session| session.get("session_id").and_then(|id| id.text()).as_deref() == Some("all"))
            .and_then(|session| session.get("status")?.text());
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
   let at = now();
   let root = kit::column(PAGE_ROOT, Space::Md)?;
   let body = kit::scroll()?;
   let column = kit::column(0, Space::Md)?;
   if let Some((status, since)) = log.last() {
      kit::add(
         &column,
         kit::text(&format!("Right now: {} since {}", label(status), clock::short(*since)), TextStyle::Body),
      );
   }
   let today = totals(log, clock::day_start(at), at);
   let week = totals(log, at.saturating_sub(7 * DAY_MS), at);
   for (title, sums) in [("Today", today), ("Last 7 days", week)] {
      let card = kit::card(Some(title), None)?;
      let mut any = false;
      for (slot, status) in STATUSES.iter().enumerate() {
         if sums[slot] == 0 {
            continue;
         }
         any = true;
         let line = kit::row(0, Space::Sm)?;
         kit::add(&line, kit::tinted("\u{25cf}", TextStyle::Label, color(status)));
         kit::add(&line, kit::text(label(status), TextStyle::Body));
         kit::add(&line, kit::text(&duration(sums[slot]), TextStyle::Muted));
         card.insert(&line, None);
      }
      if !any {
         kit::add(&card, kit::text("Nothing counted yet.", TextStyle::Muted));
      }
      column.insert(&card, None);
   }
   let recent = kit::card(Some("Recent changes"), None)?;
   for index in (0..log.len()).rev().take(RECENT_SHOWN) {
      let (status, when) = &log[index];
      let line = match index.checked_sub(1).and_then(|before| log.get(before)) {
         Some((before, _)) => format!("{} · {} → {}", clock::short(*when), label(before), label(status)),
         None => format!("{} · {}", clock::short(*when), label(status)),
      };
      kit::add(&recent, kit::tinted(&line, TextStyle::Body, color(status)));
   }
   column.insert(&recent, None);
   kit::add(
      &column,
      kit::text(
         "Counted on this device while Discord is open. Time while Discord was closed shows as Discord closed.",
         TextStyle::Muted,
      ),
   );
   let actions = kit::row(0, Space::Sm)?;
   kit::add(&actions, kit::button(CLEAR, "Clear the log", ButtonStyle::Danger));
   column.insert(&actions, None);
   body.insert(&column, None);
   root.insert(&body, None);
   Some(root)
}

fn open() {
   let log = STATE.with_borrow_mut(|state| {
      state.page = None;
      state.log.clone()
   });
   if log.is_empty() {
      toast("Nothing logged yet. Your status is recorded from now on");
      return;
   }
   let Some(root) = build(&log) else {
      toast("The log could not be opened");
      return;
   };
   match open_page("Your visibility", &root) {
      Ok(mounted) => STATE.with_borrow_mut(|state| state.page = Some((mounted, root))),
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: page: {}", err.name()));
         toast("The log could not be opened");
      },
   }
}

struct VisibilityLog;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Keeps a log of when you were online, idle, on do not disturb or invisible, with daily totals, shown with /visibility",
   warning: "Saves when you were online, idle or invisible, on this PC",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for VisibilityLog {
   async fn init() -> Result<(), String> {
      let mut log = load();
      let alive = storage::get(ALIVE_KEY).and_then(|text| text.trim().parse::<u64>().ok()).unwrap_or(0);
      let at = now();
      if alive > 0
         && at.saturating_sub(alive) > GAP_MS
         && log.last().is_some_and(|(status, when)| status != "closed" && *when <= alive)
      {
         log.push(("closed".to_owned(), alive));
         save(&log);
      }
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (tag, event) in [
         (READY, GatewayEvent::Ready.name()),
         (PROTO, GatewayEvent::UserSettingsProtoUpdate.name()),
         (SESSIONS, "SESSIONS_REPLACE"),
      ] {
         match subscribe(tag, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("{PLUGIN}: no {event}: {err:?}")),
         }
      }
      let command = register(COMMAND, "visibility", "Show when you were online, idle or invisible", None)
         .map_err(|err| format!("no /visibility command: {}", err.name()))?;
      let start = STATE.with_borrow_mut(|state| {
         state.log = log;
         state.alive = alive;
         state.hooks = hooks;
         state.command = Some(command);
         !std::mem::replace(&mut state.beating, true)
      });
      if start {
         defer(HEARTBEAT, 0);
      }
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      learn(tag, &payload.json());
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag != HEARTBEAT {
         return;
      }
      loop {
         let at = now();
         let known = STATE.with_borrow_mut(|state| {
            state.alive = at;
            !state.log.is_empty()
         });
         if known {
            save_alive(at);
         }
         sleep(HEARTBEAT_MS).await;
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open();
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => STATE.with_borrow_mut(|state| state.page = None),
         (CLEAR, Event::Press) => {
            let current = STATE.with_borrow_mut(|state| {
               let current = state.log.last().cloned().filter(|(status, _)| status != "closed");
               state.log.clear();
               state.page = None;
               current
            });
            if let Some((status, _)) = current {
               STATE.with_borrow_mut(|state| state.log.push((status, now())));
            }
            STATE.with_borrow(|state| save(&state.log));
            toast("Log cleared");
         },
         _ => {},
      }
   }
}
