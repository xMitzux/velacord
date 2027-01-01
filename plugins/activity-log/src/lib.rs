use velacord_sdk::{
   ToJson as _,
   build,
   clock,
   commands::Slash,
   friends,
   names,
   options::OptionRow,
   page,
};
mod opts;

use std::collections::HashMap;

use velacord_sdk::{
   Spot,
   app,
   commands,
   commands::Call,
   events,
   events::Heard,
   options,
   screen,
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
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
   open:   HashMap<(u64, String), usize>,
   music:  bool,
   search: String,
}

velacord_sdk::memory! {
   STATE: State;
   ENTRIES: Option<Vec<Entry>>;
   SAVING: Cell<bool>;
}

fn with_entries<R>(work: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
   ENTRIES.with_borrow_mut(|entries| {
      let list = entries.get_or_insert_with(|| {
         let mut saved = store::load::<Vec<Entry>>(KEY).unwrap_or_default();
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

fn write_shortly() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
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
   if let Err(err) = store::write(KEY, &json) {
      app::warn(&format!("saving the activity log: {}", err.name()));
      screen::toast("Couldn't save the activity log");
   }
}

fn wanted(act: &friends::Act) -> bool {
   act.kind != friends::LISTENING || STATE.with_borrow(|state| state.music)
}

async fn on_seen(seen: friends::Seen) {
   if !friends::is_friend(seen.user) {
      return;
   }
   let at = app::clock();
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
         write_shortly();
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
      let name = names::person(seen.user).await;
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
      write_shortly();
   }
}

fn verb(kind: i64) -> &'static str {
   match kind {
      friends::STREAMING => "streamed",
      friends::LISTENING => "listened to",
      friends::WATCHING => "watched",
      friends::COMPETING => "competed in",
      _ => "played",
   }
}

fn build() -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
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
      build::add(
         &column,
         build::text(
            if entries.is_empty() {
               "Nothing logged yet. Games and other activities of your friends show up here while your Discord is open."
            } else {
               "Nothing matches your search."
            },
            Lettering::Quiet,
         ),
      );
   }
   let mut day = None;
   for entry in matching {
      let entry_day = clock::day(entry.start);
      if day != Some(entry_day) {
         day = Some(entry_day);
         build::add(
            &column,
            build::text(&clock::short_date(entry.start), Lettering::Title),
         );
      }
      let running = entry.end == 0;
      let end = if running { app::clock() } else { entry.end };
      let accent = match entry.kind {
         friends::LISTENING => PINK,
         friends::STREAMING => RED,
         _ => VIOLET,
      };
      let card = build::card(
         Some(&format!(
            "{} {} {}",
            entry.name,
            verb(entry.kind),
            entry.what
         )),
         Some(accent),
      )?;
      let when = if running {
         format!(
            "Since {} \u{b7} {} so far",
            clock::time(entry.start),
            clock::span(end.saturating_sub(entry.start))
         )
      } else {
         format!(
            "{}\u{2013}{} \u{b7} {}",
            clock::time(entry.start),
            clock::time(entry.end),
            clock::span(end.saturating_sub(entry.start))
         )
      };
      build::add(&card, build::text(&when, Lettering::Quiet));
      if let Some(detail) = &entry.detail {
         build::add(&card, build::text(detail, Lettering::Normal));
      }
      column.put(&card, None);
   }
   let footer = build::row(0, Gap::Small)?;
   build::add(
      &footer,
      build::button(EXPORT, "Copy as JSON", ButtonLook::Second),
   );
   build::add(
      &footer,
      build::button(WIPE, "Delete the activity log", ButtonLook::Danger),
   );
   column.put(&footer, None);
   build::add(
      &column,
      build::text(
         "Only what your friends show as their activity while your Discord is open. Keeps the last 600 entries.",
         Lettering::Quiet,
      ),
   );
   Some(column)
}

fn open() {
   STATE.with_borrow_mut(|state| state.search.clear());
   if page::open_with(
      "Activity log",
      PAGE_ROOT,
      build::search(SEARCH, "", "Search by name or game"),
   ) {
      page::fill(build());
   }
}

async fn wipe() {
   let picked = screen::ask(
      Some("Delete the activity log?".to_owned()),
      Some("This deletes everything logged so far.".to_owned()),
      screen::risky_or_cancel("Delete"),
   )
   .await;
   if picked != Some(0) {
      screen::toast("All of it is still there");
      return;
   }
   with_entries(Vec::clear);
   STATE.with_borrow_mut(|state| state.open.clear());
   save_now();
   screen::toast("Activity log deleted");
   page::fill(build());
}

struct ActivityLog;

#[velacord_sdk::plugin(
   description: "Keeps a log of what your friends played, watched and streamed, from when to when, so you can look it up later with /activitylog",
   warning: "Saves the names and activities of your friends with times on this PC, up to 600 entries",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ActivityLog {
   async fn start() -> Result<(), String> {
      options::show(&[
         OptionRow::switch(
            [
               "music",
               "Also music",
               "Also log songs your friends listen to. This makes the log much longer",
            ],
            false,
         ),
         OptionRow::button([
            "open",
            "Open the activity log",
            "Shows what your friends did and when",
         ]),
         OptionRow::button([
            "wipe",
            "Delete the activity log",
            "Deletes everything logged so far",
         ]),
      ]);
      if !events::watch(friends::EVENTS.map(|event| (HOOK_PRESENCE, event))) {
         return Err("This Discord version doesn't share what friends are doing".to_owned());
      }
      Slash::new("activitylog", "See what your friends played and when").offer(COMMAND);
      STATE.with_borrow_mut(|state| {
         state.music = opts::flag("music", false);
      });
      friends::load().await;
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      for seen in friends::handle(&payload.name, payload) {
         on_seen(seen).await;
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         app::sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open();
      commands::Answer::Nothing
   }

   async fn changed(_key: String, _value: options::Value) {
      STATE.with_borrow_mut(|state| state.music = opts::flag("music", false));
   }

   async fn pressed(key: String) {
      if key == "wipe" {
         wipe().await;
      } else {
         open();
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => page::close(),
         (SEARCH, Touch::Typed(text) | Touch::Entered(text)) => {
            STATE.with_borrow_mut(|state| state.search = text);
            page::fill(build());
         },
         (WIPE, Touch::Pressed) => wipe().await,
         (EXPORT, Touch::Pressed) => {
            screen::copy(&with_entries(|entries| entries.to_json()));
            screen::toast("Copied the activity log as JSON");
         },
         _ => {},
      }
   }

   async fn account(_user: u64) {
      friends::switched().await;
   }
}
