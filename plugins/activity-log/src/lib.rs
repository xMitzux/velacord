mod cache;
mod clock;
mod kit;
mod opts;
mod page;
mod presence;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::HashMap,
};

use exports::velacord::plugin::{
   commands_handler::Outcome,
   ui_handler::Event,
};
use velacord::plugin::{
   commands::{
      Command,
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
   log::{
      Level,
      write,
   },
   settings::{
      Value as SettingValue,
      define,
   },
   storage,
   types::Place,
   ui::{
      ButtonStyle,
      Choice,
      Node,
      Space,
      TextStyle,
      choose,
      copy,
      toast,
   },
};

const HOOK_PRESENCE: u32 = 1;
const HOOK_SAVE: u32 = 2;
const COMMAND: u32 = 3;
const PAGE_ROOT: u32 = 10;
const SEARCH: u32 = 11;
const WIPE: u32 = 12;
const EXPORT: u32 = 13;
const KEY: &str = "log";
const KEEP: usize = 600;
const SHOWN: usize = 80;
const SAVE_DELAY_MS: u32 = 15_000;
const SHORT_MS: u64 = 60_000;
const VIOLET: u32 = 0x7C_5CF6;
const PINK: u32 = 0xEB_459E;
const RED: u32 = 0xED_4245;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Entry {
   user:   u64,
   name:   String,
   kind:   i64,
   what:   String,
   detail: Option<String>,
   start:  u64,
   end:    u64,
   late:   bool,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Subscription>,
   command: Option<Command>,
   open:    HashMap<(u64, String), usize>,
   music:   bool,
   search:  String,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static ENTRIES: RefCell<Option<Vec<Entry>>> = const { RefCell::new(None) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
}

fn with_entries<R>(work: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
   ENTRIES.with_borrow_mut(|entries| {
      let list = entries.get_or_insert_with(|| {
         let mut saved = storage::get(KEY)
            .and_then(|text| Vec::<Entry>::parse(&text))
            .unwrap_or_default();
         for entry in &mut saved {
            if entry.end == 0 {
               entry.end = entry.start;
            }
         }
         saved
      });
      work(list)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let json = with_entries(|entries| {
      if entries.len() > KEEP {
         let extra = entries.len() - KEEP;
         entries.drain(..extra);
         STATE.with_borrow_mut(|state| {
            state.open.retain(|_, index| *index >= extra);
            for index in state.open.values_mut() {
               *index -= extra;
            }
         });
      }
      entries.to_json()
   });
   if let Err(err) = storage::set(KEY, &json) {
      write(Level::Warn, &format!("saving the activity log: {}", err.name()));
      toast("Couldn't save the activity log");
   }
}

fn wanted(act: &presence::Act) -> bool {
   act.kind != presence::LISTENING || STATE.with_borrow(|state| state.music)
}

async fn on_seen(seen: presence::Seen) {
   if !presence::is_friend(seen.user) {
      return;
   }
   let at = now();
   for act in seen.stopped() {
      let key = (seen.user, act.name.clone());
      if let Some(index) = STATE.with_borrow_mut(|state| state.open.remove(&key)) {
         let drop_short = with_entries(|entries| {
            let Some(entry) = entries.get_mut(index) else {
               return false;
            };
            entry.end = at;
            !entry.late && at.saturating_sub(entry.start) < SHORT_MS
         });
         if drop_short && index + 1 == with_entries(|entries| entries.len()) {
            with_entries(|entries| entries.pop());
         }
         save_soon();
      }
   }
   for act in seen.started() {
      if !wanted(&act) {
         continue;
      }
      let key = (seen.user, act.name.clone());
      if STATE.with_borrow(|state| state.open.contains_key(&key)) {
         continue;
      }
      let name = cache::user_name(seen.user).await;
      let late = seen.seeding || !act.fresh();
      let start = match act.started {
         Some(started) if started <= at => started,
         _ => at,
      };
      let index = with_entries(|entries| {
         entries.push(Entry {
            user: seen.user,
            name,
            kind: act.kind,
            what: act.name.clone(),
            detail: act.state.clone().or(act.details.clone()),
            start,
            end: 0,
            late,
         });
         entries.len() - 1
      });
      STATE.with_borrow_mut(|state| state.open.insert(key, index));
      save_soon();
   }
}

fn verb(kind: i64) -> &'static str {
   match kind {
      presence::STREAMING => "streamed",
      presence::LISTENING => "listened to",
      presence::WATCHING => "watched",
      presence::COMPETING => "competed in",
      _ => "played",
   }
}

fn build() -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let search = STATE.with_borrow(|state| state.search.to_lowercase());
   let entries = with_entries(|entries| entries.clone());
   let matching = entries
      .iter()
      .rev()
      .filter(|entry| {
         search.is_empty()
            || entry.name.to_lowercase().contains(&search)
            || entry.what.to_lowercase().contains(&search)
      })
      .take(SHOWN)
      .collect::<Vec<_>>();
   if matching.is_empty() {
      kit::add(
         &column,
         kit::text(
            if entries.is_empty() {
               "Nothing logged yet. Games and other activities of your friends show up here while your Discord is open."
            } else {
               "Nothing matches your search."
            },
            TextStyle::Muted,
         ),
      );
   }
   let mut day = None;
   for entry in matching {
      let entry_day = clock::day(entry.start);
      if day != Some(entry_day) {
         day = Some(entry_day);
         kit::add(&column, kit::text(&clock::date(entry.start), TextStyle::Heading));
      }
      let running = entry.end == 0;
      let end = if running { now() } else { entry.end };
      let accent = match entry.kind {
         presence::LISTENING => PINK,
         presence::STREAMING => RED,
         _ => VIOLET,
      };
      let card = kit::card(Some(&format!("{} {} {}", entry.name, verb(entry.kind), entry.what)), Some(accent))?;
      let when = if running {
         format!("Since {} \u{b7} {} so far", clock::time(entry.start), clock::span(end.saturating_sub(entry.start)))
      } else {
         format!(
            "{}\u{2013}{} \u{b7} {}",
            clock::time(entry.start),
            clock::time(entry.end),
            clock::span(end.saturating_sub(entry.start))
         )
      };
      kit::add(&card, kit::text(&when, TextStyle::Muted));
      if let Some(detail) = &entry.detail {
         kit::add(&card, kit::text(detail, TextStyle::Body));
      }
      column.insert(&card, None);
   }
   let footer = kit::row(0, Space::Sm)?;
   kit::add(&footer, kit::button(EXPORT, "Copy as JSON", ButtonStyle::Secondary));
   kit::add(&footer, kit::button(WIPE, "Delete the activity log", ButtonStyle::Danger));
   column.insert(&footer, None);
   kit::add(
      &column,
      kit::text(
         "Only what your friends show as their activity while your Discord is open. Keeps the last 600 entries.",
         TextStyle::Muted,
      ),
   );
   Some(column)
}

fn open() {
   STATE.with_borrow_mut(|state| state.search.clear());
   if page::open_with("Activity log", PAGE_ROOT, kit::search(SEARCH, "", "Search by name or game")) {
      page::fill(build());
   }
}

async fn wipe() {
   let picked = choose(
      Some("Delete the activity log?".to_owned()),
      Some("This deletes everything logged so far.".to_owned()),
      vec![
         Choice {
            label:  "Delete".to_owned(),
            icon:   None,
            danger: true,
         },
         Choice {
            label:  "Cancel".to_owned(),
            icon:   None,
            danger: false,
         },
      ],
   )
   .await;
   if picked != Some(0) {
      toast("Nothing was deleted");
      return;
   }
   with_entries(Vec::clear);
   STATE.with_borrow_mut(|state| state.open.clear());
   save_now();
   toast("Activity log deleted");
   page::fill(build());
}

struct ActivityLog;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Keeps a log of what your friends played, watched and streamed, from when to when, so you can look it up later with /activitylog",
   warning: "Saves the names and activities of your friends with times on this PC, up to 600 entries",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ActivityLog {
   async fn init() -> Result<(), String> {
      define(&[
         opts::switch("music", "Also music", "Also log songs your friends listen to. This makes the log much longer", false),
         opts::button("open", "Open the activity log", "Shows what your friends did and when"),
         opts::button("wipe", "Delete the activity log", "Deletes everything logged so far"),
      ]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for event in presence::EVENTS {
         match subscribe(HOOK_PRESENCE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share what friends are doing".to_owned());
      }
      let command = register(COMMAND, "activitylog", "See what your friends played and when", None)
         .inspect_err(|err| write(Level::Info, &format!("no /activitylog: {err:?}")))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
         state.music = opts::flag("music", false);
      });
      presence::load_friends().await;
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      for seen in presence::handle(&payload.event(), &payload.json()) {
         on_seen(seen).await;
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open();
      Outcome::None
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      STATE.with_borrow_mut(|state| state.music = opts::flag("music", false));
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         "open" => open(),
         "wipe" => wipe().await,
         _ => {},
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => page::close(),
         (SEARCH, Event::Input(text) | Event::Submit(text)) => {
            STATE.with_borrow_mut(|state| state.search = text);
            page::fill(build());
         },
         (WIPE, Event::Press) => wipe().await,
         (EXPORT, Event::Press) => {
            copy(&with_entries(|entries| entries.to_json()));
            toast("Copied the activity log as JSON");
         },
         _ => {},
      }
   }
}
