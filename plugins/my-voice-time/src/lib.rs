use velacord_sdk::{
   ToJson as _,
   build,
};
mod cache;
mod clock;
mod opts;
mod page;
mod voice;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::HashMap,
};

use velacord_sdk::{
   Spot,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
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

const HOOK_VOICE: u32 = 1;
const HOOK_TICK: u32 = 2;
const HOOK_SAVE: u32 = 3;
const COMMAND: u32 = 4;
const PAGE_ROOT: u32 = 10;
const WIPE: u32 = 11;
const EXPORT: u32 = 12;
const KEY: &str = "time";
const KEEP_DAYS: i64 = 60;
const ROW_LIMIT: usize = 4000;
const TICK_MS: u32 = 60_000;
const SAVE_DELAY_MS: u32 = 10_000;
const STALE_MS: u64 = 5 * 60_000;
const STREAK_MIN_MS: u64 = 5 * 60_000;
const SHOWN: usize = 10;
const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x5B_8DEF;
const AMBER: u32 = 0xF0_B232;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct DayTime {
   day:     i64,
   channel: u64,
   guild:   Option<u64>,
   ms:      u64,
   mic_ms:  u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Saved {
   since:   u64,
   longest: u64,
   days:    Vec<DayTime>,
}

#[derive(Clone, Copy)]
struct Open {
   channel:   u64,
   guild:     Option<u64>,
   mute:      bool,
   counted:   u64,
   joined_at: u64,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Listener>,
   command: Option<Command>,
   open:    Option<Open>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static SAVED: RefCell<Option<Saved>> = const { RefCell::new(None) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
}

fn with_saved<R>(work: impl FnOnce(&mut Saved) -> R) -> R {
   SAVED.with_borrow_mut(|saved| {
      let saved = saved.get_or_insert_with(|| {
         store::load::<Saved>(KEY).unwrap_or_else(|| {
            Saved {
               since: app::clock(),
               ..Saved::default()
            }
         })
      });
      work(saved)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let json = with_saved(|saved| {
      let oldest = clock::day(app::clock()) - KEEP_DAYS;
      saved.days.retain(|entry| entry.day > oldest);
      if saved.days.len() > ROW_LIMIT {
         let extra = saved.days.len() - ROW_LIMIT;
         saved.days.drain(..extra);
      }
      saved.to_json()
   });
   if let Err(err) = store::write(KEY, &json) {
      app::warn(&format!("saving voice time: {}", err.name()));
      screen::toast("Couldn't save your voice time");
   }
}

fn add_time(open: &Open, until: u64) {
   let elapsed = until.saturating_sub(open.counted);
   if elapsed == 0 || elapsed > STALE_MS + u64::from(TICK_MS) {
      return;
   }
   let mic = if open.mute { 0 } else { elapsed };
   let today = clock::day(until);
   with_saved(|saved| {
      match saved
         .days
         .iter_mut()
         .find(|entry| entry.day == today && entry.channel == open.channel)
      {
         Some(entry) => {
            entry.ms += elapsed;
            entry.mic_ms += mic;
         },
         None => {
            saved.days.push(DayTime {
               day:     today,
               channel: open.channel,
               guild:   open.guild,
               ms:      elapsed,
               mic_ms:  mic,
            });
         },
      }
      saved.longest = saved.longest.max(until.saturating_sub(open.joined_at));
   });
   save_soon();
}

fn settle(next: Option<voice::Voice>) {
   let at = app::clock();
   let before = STATE.with_borrow(|state| state.open);
   if let Some(open) = before.as_ref() {
      add_time(open, at);
   }
   let open = next.map(|voice| {
      Open {
         channel:   voice.channel,
         guild:     voice.guild,
         mute:      voice.mute || voice.deaf,
         counted:   at,
         joined_at: match before {
            Some(open) if open.channel == voice.channel => open.joined_at,
            _ => at,
         },
      }
   });
   STATE.with_borrow_mut(|state| state.open = open);
}

fn tick() {
   let at = app::clock();
   let open = STATE.with_borrow_mut(|state| {
      let open = state.open?;
      if let Some(live) = state.open.as_mut() {
         live.counted = at;
      }
      Some(open)
   });
   if let Some(open) = open {
      add_time(&open, at);
   }
}

struct Totals {
   today:    u64,
   week:     u64,
   month:    u64,
   mic:      u64,
   channels: Vec<(u64, Option<u64>, u64)>,
   servers:  Vec<(Option<u64>, u64)>,
   streak:   u64,
   best:     u64,
   active:   u64,
}

fn totals() -> Totals {
   let today = clock::day(app::clock());
   with_saved(|saved| {
      let within = |days: i64| {
         saved
            .days
            .iter()
            .filter(|entry| entry.day > today - days)
            .map(|entry| entry.ms)
            .sum::<u64>()
      };
      let mut channels: HashMap<u64, (Option<u64>, u64)> = HashMap::new();
      let mut servers: HashMap<Option<u64>, u64> = HashMap::new();
      let mut per_day: HashMap<i64, u64> = HashMap::new();
      let mut mic = 0;
      for entry in saved.days.iter().filter(|entry| entry.day > today - 30) {
         let slot = channels.entry(entry.channel).or_insert((entry.guild, 0));
         slot.1 += entry.ms;
         *servers.entry(entry.guild).or_default() += entry.ms;
         mic += entry.mic_ms;
      }
      for entry in &saved.days {
         *per_day.entry(entry.day).or_default() += entry.ms;
      }
      let mut channels = channels
         .into_iter()
         .map(|(channel, (guild, ms))| (channel, guild, ms))
         .collect::<Vec<_>>();
      channels.sort_by_key(|entry| std::cmp::Reverse(entry.2));
      let mut servers = servers.into_iter().collect::<Vec<_>>();
      servers.sort_by_key(|entry| std::cmp::Reverse(entry.1));
      let mut days = per_day
         .iter()
         .filter(|(_, ms)| **ms >= STREAK_MIN_MS)
         .map(|(day, _)| *day)
         .collect::<Vec<_>>();
      days.sort_unstable();
      let (mut best, mut run) = (0u64, 0u64);
      let mut previous = None;
      for day in &days {
         run = if previous == Some(day - 1) {
            run + 1
         } else {
            1
         };
         best = best.max(run);
         previous = Some(*day);
      }
      let mut streak = 0u64;
      let mut cursor = if days.contains(&today) {
         today
      } else {
         today - 1
      };
      while days.contains(&cursor) {
         streak += 1;
         cursor -= 1;
      }
      Totals {
         today: within(1),
         week: within(7),
         month: within(30),
         mic,
         channels,
         servers,
         streak,
         best,
         active: days.iter().filter(|day| **day > today - 30).count() as u64,
      }
   })
}

fn span_or_dash(ms: u64) -> String {
   if ms < 60_000 {
      "\u{2014}".to_owned()
   } else {
      clock::span(ms)
   }
}

fn days_word(count: u64) -> String {
   cache::plural(count, "day", "days")
}

async fn build() -> Option<Node> {
   tick();
   let totals = totals();
   let (since, longest) = with_saved(|saved| (saved.since, saved.longest));
   let column = build::column(0, Gap::Medium)?;
   let tiles = build::row(0, Gap::Small)?;
   build::add(
      &tiles,
      build::stat("Today", &span_or_dash(totals.today), None, Some(VIOLET)),
   );
   build::add(
      &tiles,
      build::stat(
         "Last 7 days",
         &span_or_dash(totals.week),
         None,
         Some(VIOLET),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Last 30 days",
         &span_or_dash(totals.month),
         Some(&format!("on {} of 30", days_word(totals.active))),
         Some(BLUE),
      ),
   );
   let mic_share = if totals.month == 0 {
      0
   } else {
      totals.mic * 100 / totals.month
   };
   build::add(
      &tiles,
      build::stat(
         "Mic on",
         &format!("{mic_share}%"),
         Some("of your voice time in 30 days"),
         Some(GREEN),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Voice streak",
         &days_word(totals.streak),
         Some(&format!("longest {}", days_word(totals.best))),
         Some(AMBER),
      ),
   );
   build::add(
      &tiles,
      build::stat("Longest call", &span_or_dash(longest), None, Some(AMBER)),
   );
   column.put(&tiles, None);
   let card = build::card(Some("Channels you spend the most time in"), Some(BLUE))?;
   if totals.channels.is_empty() {
      build::add(
         &card,
         build::text(
            "Nothing counted yet. Join a voice channel or call and it shows up here.",
            Lettering::Quiet,
         ),
      );
   }
   for (channel, guild, ms) in totals.channels.iter().take(SHOWN) {
      let label = cache::place_label(*channel, *guild).await;
      build::add(
         &card,
         build::text(
            &format!("{label} \u{b7} {}", clock::span(*ms)),
            Lettering::Normal,
         ),
      );
   }
   column.put(&card, None);
   let card = build::card(Some("Servers"), Some(VIOLET))?;
   for (guild, ms) in totals.servers.iter().take(SHOWN) {
      let label = match guild {
         Some(guild) => {
            cache::server_name(*guild)
               .await
               .unwrap_or_else(|| "A server".to_owned())
         },
         None => "Private calls".to_owned(),
      };
      build::add(
         &card,
         build::text(
            &format!("{label} \u{b7} {}", clock::span(*ms)),
            Lettering::Normal,
         ),
      );
   }
   column.put(&card, None);
   build::add(
      &column,
      build::text(
         &format!(
            "Counts your own time in voice while Discord is open, since {}. Keeps the last 60 days. A streak day needs at least 5 minutes.",
            clock::date(since)
         ),
         Lettering::Quiet,
      ),
   );
   let footer = build::row(0, Gap::Small)?;
   build::add(
      &footer,
      build::button(EXPORT, "Copy as JSON", ButtonLook::Second),
   );
   build::add(
      &footer,
      build::button(WIPE, "Delete my voice time", ButtonLook::Danger),
   );
   column.put(&footer, None);
   Some(column)
}

async fn open() {
   if page::open("My voice time", PAGE_ROOT) {
      page::fill(build().await);
   }
}

async fn wipe() {
   let picked = screen::ask(
      Some("Delete your voice time?".to_owned()),
      Some("This deletes every minute counted so far.".to_owned()),
      screen::risky_or_cancel("Delete"),
   )
   .await;
   if picked != Some(0) {
      screen::toast("Nothing was deleted");
      return;
   }
   SAVED.set(Some(Saved {
      since: app::clock(),
      ..Saved::default()
   }));
   save_now();
   screen::toast("Your voice time was deleted");
   if page::is_open() {
      page::fill(build().await);
   }
}

struct MyVoiceTime;

#[velacord_sdk::plugin(
   description: "Counts how long you spend in voice each day and in which channels and servers, with your mic-on share and voice streak, on a page and with /voicetime",
   version: "1.0.2",
   author: "Velacord",
   warning: "Saves how long you were in which voice channel on this PC, for the last 60 days",
   enabled: false,
)]
impl Plugin for MyVoiceTime {
   async fn start() -> Result<(), String> {
      options::show(&[
         opts::button(
            "open",
            "Open my voice time",
            "Shows how long you spent in voice",
         ),
         opts::button(
            "wipe",
            "Delete my voice time",
            "Deletes every minute counted so far",
         ),
      ]);
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for event in voice::EVENTS {
         match events::listen(HOOK_VOICE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share voice updates with plugins".to_owned());
      }
      let command = commands::add(
         COMMAND,
         "voicetime",
         "See how long you spent in voice",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("no /voicetime: {err:?}")))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
      });
      if let Some(me) = app::me() {
         settle(voice::of(me));
      }
      app::later(HOOK_TICK, 0);
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let Some(me) = app::me() else {
         return;
      };
      let changes = voice::handle(&payload.name.clone(), payload);
      if changes.contains(&me) {
         settle(voice::of(me));
      }
   }

   async fn later(tag: u32, _id: u64) {
      match tag {
         HOOK_SAVE => {
            app::sleep(SAVE_DELAY_MS).await;
            SAVING.set(false);
            save_now();
         },
         HOOK_TICK => {
            loop {
               app::sleep(TICK_MS).await;
               tick();
            }
         },
         _ => {},
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open().await;
      commands::Answer::Nothing
   }

   async fn pressed(key: String) {
      match key.as_str() {
         "open" => open().await,
         "wipe" => wipe().await,
         _ => {},
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => page::close(),
         (WIPE, Touch::Pressed) => wipe().await,
         (EXPORT, Touch::Pressed) => {
            screen::copy(&with_saved(|saved| saved.to_json()));
            screen::toast("Copied your voice time as JSON");
         },
         _ => {},
      }
   }
}
