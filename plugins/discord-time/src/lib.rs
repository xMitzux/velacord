mod clock;
mod kit;
mod names;
mod page;

use std::cell::RefCell;

use exports::velacord::plugin::{
   commands_handler::Outcome,
   ui_handler::Event,
};
use velacord::plugin::{
   commands::{
      Command,
      register,
   },
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   log::{
      Level,
      write,
   },
   settings::{
      Kind,
      Spec,
      Value as SettingValue,
      define,
   },
   storage,
   types::Place,
   ui::{
      ButtonStyle,
      Node,
      Space,
      TextStyle,
      copy,
      current_place,
      toast,
   },
};

use crate::page::Page;

const DATA_KEY: &str = "time";
const DAY_LIMIT: i64 = 120;
const PLACE_LIMIT: usize = 300;
const TODAY_LIMIT: usize = 60;
const POLL_MS: u32 = 30_000;
const MOST_PER_TICK_MS: u64 = 45_000;
const SAVE_EVERY_TICKS: u32 = 4;
const PLACES_SHOWN: usize = 10;

const HOOK_LOOP: u32 = 1;
const COMMAND: u32 = 3;
const PAGE_ROOT: u32 = 10;
const COPY_TEXT: u32 = 11;
const RESET: u32 = 12;

const SERVER: u8 = 0;
const PRIVATE: u8 = 1;
const ELSEWHERE: u8 = 2;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct DayTime {
   #[json(rename = "d", default)]
   day: i64,
   #[json(rename = "t", default)]
   ms:  u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Spot {
   #[json(rename = "k", default)]
   kind: u8,
   #[json(rename = "i", default)]
   id:   u64,
   #[json(rename = "n", default)]
   name: String,
   #[json(rename = "t", default)]
   ms:   u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Times {
   #[json(default)]
   since:     u64,
   #[json(default)]
   days:      Vec<DayTime>,
   #[json(default)]
   places:    Vec<Spot>,
   #[json(default)]
   today:     i64,
   #[json(default)]
   today_at:  Vec<Spot>,
}

thread_local! {
   static DATA: RefCell<Option<Times>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn with_times<R>(work: impl FnOnce(&mut Times) -> R) -> R {
   DATA.with_borrow_mut(|data| {
      let times = data.get_or_insert_with(|| {
         storage::get(DATA_KEY)
            .and_then(|text| Times::parse(&text))
            .filter(|times| times.since > 0)
            .unwrap_or_else(|| {
               Times {
                  since: now(),
                  ..Times::default()
               }
            })
      });
      work(times)
   })
}

fn by_time(list: &mut [Spot]) {
   list.sort_by_key(|spot| std::cmp::Reverse(spot.ms));
}

fn save_now() {
   let json = with_times(|times| {
      by_time(&mut times.places);
      times.places.truncate(PLACE_LIMIT);
      by_time(&mut times.today_at);
      times.today_at.truncate(TODAY_LIMIT);
      times.to_json()
   });
   if let Err(err) = storage::set(DATA_KEY, &json) {
      write(Level::Warn, &format!("discord-time: saving failed: {}", err.name()));
   }
}

fn define_settings() {
   define(&[Spec {
      key:         "open".to_owned(),
      title:       "Open Discord time".to_owned(),
      description: Some(
         "See how long Discord was open each day and which servers and DMs were on screen. You can also type /discordtime"
            .to_owned(),
      ),
      kind:        Kind::Button(None),
   }]);
}

fn where_now() -> (u8, u64) {
   let place = current_place();
   match (place.guild, place.channel) {
      (Some(guild), _) => (SERVER, guild),
      (None, Some(channel)) => (PRIVATE, channel),
      (None, None) => (ELSEWHERE, 0),
   }
}

async fn name_of(kind: u8, id: u64) -> String {
   match kind {
      SERVER => names::server_name(id).await.unwrap_or_else(|| "Unknown server".to_owned()),
      PRIVATE => names::chat_label(id, current_user()).await.1,
      _ => "Friends list and other screens".to_owned(),
   }
}

fn add_to(list: &mut Vec<Spot>, kind: u8, id: u64, name: Option<&String>, ms: u64, limit: usize) {
   match list.iter_mut().find(|spot| spot.kind == kind && spot.id == id) {
      Some(spot) => {
         spot.ms += ms;
         if let Some(name) = name {
            spot.name.clone_from(name);
         }
      },
      None => {
         if list.len() >= limit * 2 {
            by_time(list);
            list.truncate(limit);
         }
         list.push(Spot {
            kind,
            id,
            name: name.cloned().unwrap_or_else(|| "Unknown".to_owned()),
            ms,
         });
      },
   }
}

async fn tick(counted: u64) {
   let (kind, id) = where_now();
   let known = with_times(|times| times.places.iter().any(|spot| spot.kind == kind && spot.id == id));
   let name = if known { None } else { Some(name_of(kind, id).await) };
   let today = clock::day(now());
   with_times(|times| {
      match times.days.iter_mut().find(|entry| entry.day == today) {
         Some(entry) => entry.ms += counted,
         None => {
            times.days.push(DayTime {
               day: today,
               ms:  counted,
            });
         },
      }
      times.days.retain(|entry| entry.day > today - DAY_LIMIT);
      if times.today != today {
         times.today = today;
         times.today_at.clear();
      }
      add_to(&mut times.places, kind, id, name.as_ref(), counted, PLACE_LIMIT);
      let today_name = name.clone().or_else(|| {
         times.places.iter().find(|spot| spot.kind == kind && spot.id == id).map(|spot| spot.name.clone())
      });
      add_to(&mut times.today_at, kind, id, today_name.as_ref(), counted, TODAY_LIMIT);
   });
}

fn time_on(times: &Times, day: i64) -> u64 {
   times.days.iter().filter(|entry| entry.day == day).map(|entry| entry.ms).sum()
}

fn span(ms: u64) -> String {
   if ms < 60_000 {
      return "less than a minute".to_owned();
   }
   clock::span(ms)
}

fn day_label(day: i64, back: i64) -> String {
   match back {
      0 => "Today".to_owned(),
      1 => "Yesterday".to_owned(),
      _ => {
         let (year, month, day_of_month) = clock::civil(day);
         format!(
            "{day_of_month} {} {year}",
            ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][month]
         )
      },
   }
}

fn week_rows(times: &Times) -> Vec<(String, String)> {
   let today = clock::day(now());
   (0..7)
      .map(|back| (day_label(today - back, back), span(time_on(times, today - back))))
      .collect()
}

fn top(list: &[Spot]) -> Vec<Spot> {
   let mut sorted = list.to_vec();
   by_time(&mut sorted);
   sorted.truncate(PLACES_SHOWN);
   sorted
}

fn today_list(times: &Times) -> Vec<Spot> {
   if times.today == clock::day(now()) { top(&times.today_at) } else { Vec::new() }
}

fn summary(times: &Times) -> String {
   let today = clock::day(now());
   let week = (0..7).map(|back| time_on(times, today - back)).sum::<u64>();
   format!(
      "Open for {} today and {} in the last 7 days.",
      span(time_on(times, today)),
      span(week)
   )
}

const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x5B_8DEF;
const GOLD: u32 = 0xF6_C453;

fn tile_span(ms: u64) -> String {
   if ms == 0 { "\u{2014}".to_owned() } else { span(ms) }
}

fn spot_card(title: &str, accent: u32, spots: Vec<Spot>, empty: &str) -> Option<Node> {
   let card = kit::card(Some(title), Some(accent))?;
   if spots.is_empty() {
      kit::add(&card, kit::text(empty, TextStyle::Muted));
   }
   for (index, spot) in spots.into_iter().enumerate() {
      if index > 0 {
         kit::add(&card, kit::divider());
      }
      let entry = kit::column(0, Space::Xs)?;
      kit::add(&entry, kit::text(&spot.name, TextStyle::Label));
      kit::add(&entry, kit::text(&span(spot.ms), TextStyle::Muted));
      card.insert(&entry, None);
   }
   Some(card)
}

fn content_node(times: &Times) -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let today = clock::day(now());
   let week = (0..7).map(|back| time_on(times, today - back)).sum::<u64>();
   let overview = kit::card(Some("Discord time"), Some(VIOLET))?;
   let tiles = kit::row(0, Space::Sm)?;
   kit::add(&tiles, kit::stat("Today", &tile_span(time_on(times, today)), Some("open today"), Some(VIOLET)));
   kit::add(&tiles, kit::stat("Last 7 days", &tile_span(week), Some("open this week"), Some(VIOLET)));
   overview.insert(&tiles, None);
   kit::add(
      &overview,
      kit::text(
         &format!(
            "Counting since {}. This counts the time Discord is open and which place is on screen, even when the window is in the background, not whether you are looking at it.",
            clock::date(times.since)
         ),
         TextStyle::Muted,
      ),
   );
   column.insert(&overview, None);
   let days = kit::card(Some("Last 7 days"), Some(BLUE))?;
   let day_tiles = kit::row(0, Space::Sm)?;
   for back in 0..7 {
      let ms = time_on(times, today - back);
      kit::add(&day_tiles, kit::stat(&day_label(today - back, back), &tile_span(ms), None, Some(BLUE)));
   }
   days.insert(&day_tiles, None);
   column.insert(&days, None);
   kit::add(&column, spot_card("Today", GREEN, today_list(times), "Nothing counted yet today."));
   kit::add(
      &column,
      spot_card("Where you spend the most time", GOLD, top(&times.places), "Nothing counted yet."),
   );
   let footer = kit::row(0, Space::Sm)?;
   kit::add(&footer, kit::button(COPY_TEXT, "Copy as text", ButtonStyle::Secondary));
   kit::add(&footer, kit::button(RESET, "Reset Discord time", ButtonStyle::Danger));
   column.insert(&footer, None);
   Some(column)
}

fn refresh_page() {
   if PAGE.with_borrow(Option::is_none) {
      return;
   }
   let times = with_times(|times| times.clone());
   let Some(fresh) = content_node(&times) else {
      return;
   };
   PAGE.with_borrow_mut(|page| {
      if let Some(page) = page.as_mut() {
         page.fill(fresh);
      }
   });
}

fn open_stats() {
   PAGE.set(None);
   match Page::open("Discord time", PAGE_ROOT) {
      Some(page) => {
         PAGE.set(Some(page));
         refresh_page();
      },
      None => toast("Couldn't open Discord time"),
   }
}

fn as_text(times: &Times) -> String {
   let mut lines = vec![
      format!("Discord time, counting since {}", clock::date(times.since)),
      summary(times),
      String::new(),
   ];
   for (label, detail) in week_rows(times) {
      lines.push(format!("{label}: {detail}"));
   }
   lines.push(String::new());
   for spot in top(&times.places) {
      lines.push(format!("{}: {}", spot.name, span(spot.ms)));
   }
   lines.join("\n")
}

async fn reset() {
   if !page::confirm(
      "Reset Discord time?",
      "This deletes all counted time and starts again from now.",
      "Reset",
   )
   .await
   {
      toast("Nothing was deleted");
      return;
   }
   with_times(|times| {
      *times = Times {
         since: now(),
         ..Times::default()
      };
   });
   save_now();
   refresh_page();
   toast("Discord time reset");
}

struct DiscordTime;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Shows how long Discord is open each day and which servers and DMs are on screen, counting open time rather than attention",
   warning: "Saves which servers and DMs you spend time in on this PC",
   version: "1.1.1",
   author: "Velacord",
)]
impl Plugin for DiscordTime {
   async fn init() -> Result<(), String> {
      define_settings();
      let command = register(COMMAND, "discordtime", "Shows how long Discord was open today and where", None)
         .inspect_err(|err| write(Level::Info, &format!("discord-time: no /discordtime: {err:?}")))
         .ok();
      HELD.set(command);
      with_times(|_| ());
      defer(HOOK_LOOP, 0);
      Ok(())
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag != HOOK_LOOP {
         return;
      }
      let mut last = now();
      let mut ticks = 0u32;
      loop {
         sleep(POLL_MS).await;
         let at = now();
         let counted = at.saturating_sub(last).min(MOST_PER_TICK_MS);
         last = at;
         tick(counted).await;
         ticks += 1;
         if ticks % SAVE_EVERY_TICKS == 0 {
            save_now();
         }
         refresh_page();
      }
   }

   async fn setting_pressed(key: String) {
      if key == "open" {
         save_now();
         open_stats();
      }
   }

   async fn setting_changed(_key: String, _value: SettingValue) {}

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open_stats();
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (COPY_TEXT, Event::Press) => {
            copy(&as_text(&with_times(|times| times.clone())));
            toast("Copied Discord time");
         },
         (RESET, Event::Press) => reset().await,
         _ => {},
      }
   }
}
