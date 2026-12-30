use velacord_sdk::{
   ToJson as _,
   app,
   build,
   clock,
   clock::Date,
   commands,
   commands::{
      Call,
      Slash,
   },
   names,
   options,
   options::OptionRow,
   page,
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
   #[json(name = "d", usual)]
   day: i64,
   #[json(name = "t", usual)]
   ms:  u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Spot {
   #[json(name = "k", usual)]
   kind: u8,
   #[json(name = "i", usual)]
   id:   u64,
   #[json(name = "n", usual)]
   name: String,
   #[json(name = "t", usual)]
   ms:   u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Times {
   #[json(usual)]
   since:    u64,
   #[json(usual)]
   days:     Vec<DayTime>,
   #[json(usual)]
   places:   Vec<Spot>,
   #[json(usual)]
   today:    i64,
   #[json(usual)]
   today_at: Vec<Spot>,
}

velacord_sdk::memory! {
   DATA: Option<Times>;
}

fn with_times<R>(work: impl FnOnce(&mut Times) -> R) -> R {
   DATA.with_borrow_mut(|data| {
      let times = data.get_or_insert_with(|| {
         store::load::<Times>(DATA_KEY)
            .filter(|times| times.since > 0)
            .unwrap_or_else(|| {
               Times {
                  since: app::clock(),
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
   if let Err(err) = store::write(DATA_KEY, &json) {
      app::warn(&format!("discord-time: saving failed: {}", err.name()));
   }
}

fn set_up_settings() {
   options::show(&[OptionRow::button([
      "open",
      "Open Discord time",
      "See how long Discord was open each day and which servers and DMs were on screen. You can also type /discordtime",
   ])]);
}

fn where_now() -> (u8, u64) {
   let place = screen::here();
   match (place.guild, place.channel) {
      (Some(guild), _) => (SERVER, guild),
      (None, Some(channel)) => (PRIVATE, channel),
      (None, None) => (ELSEWHERE, 0),
   }
}

async fn its_name(kind: u8, id: u64) -> String {
   match kind {
      SERVER => {
         names::server(id)
            .await
            .unwrap_or_else(|| "Unknown server".to_owned())
      },
      PRIVATE => names::chat(id, app::me()).await.1,
      _ => "Friends list and other screens".to_owned(),
   }
}

fn add_to(list: &mut Vec<Spot>, kind: u8, id: u64, name: Option<&String>, ms: u64, limit: usize) {
   match list
      .iter_mut()
      .find(|spot| spot.kind == kind && spot.id == id)
   {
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
   let known = with_times(|times| {
      times
         .places
         .iter()
         .any(|spot| spot.kind == kind && spot.id == id)
   });
   let name = if known {
      None
   } else {
      Some(its_name(kind, id).await)
   };
   let today = clock::day(app::clock());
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
      add_to(
         &mut times.places,
         kind,
         id,
         name.as_ref(),
         counted,
         PLACE_LIMIT,
      );
      let today_name = name.clone().or_else(|| {
         times
            .places
            .iter()
            .find(|spot| spot.kind == kind && spot.id == id)
            .map(|spot| spot.name.clone())
      });
      add_to(
         &mut times.today_at,
         kind,
         id,
         today_name.as_ref(),
         counted,
         TODAY_LIMIT,
      );
   });
}

fn time_on(times: &Times, day: i64) -> u64 {
   times
      .days
      .iter()
      .filter(|entry| entry.day == day)
      .map(|entry| entry.ms)
      .sum()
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
      _ => Date::of(day).short(),
   }
}

fn week_rows(times: &Times) -> Vec<(String, String)> {
   let today = clock::day(app::clock());
   (0..7)
      .map(|back| {
         (
            day_label(today - back, back),
            span(time_on(times, today - back)),
         )
      })
      .collect()
}

fn top(list: &[Spot]) -> Vec<Spot> {
   let mut sorted = list.to_vec();
   by_time(&mut sorted);
   sorted.truncate(PLACES_SHOWN);
   sorted
}

fn today_list(times: &Times) -> Vec<Spot> {
   if times.today == clock::day(app::clock()) {
      top(&times.today_at)
   } else {
      Vec::new()
   }
}

fn summary(times: &Times) -> String {
   let today = clock::day(app::clock());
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
   if ms == 0 {
      "\u{2014}".to_owned()
   } else {
      span(ms)
   }
}

fn spot_card(title: &str, accent: u32, spots: Vec<Spot>, empty: &str) -> Option<Node> {
   let card = build::card(Some(title), Some(accent))?;
   if spots.is_empty() {
      build::add(&card, build::text(empty, Lettering::Quiet));
   }
   for (index, spot) in spots.into_iter().enumerate() {
      if index > 0 {
         build::add(&card, build::line());
      }
      let entry = build::column(0, Gap::Tiny)?;
      build::add(&entry, build::text(&spot.name, Lettering::Label));
      build::add(&entry, build::text(&span(spot.ms), Lettering::Quiet));
      card.put(&entry, None);
   }
   Some(card)
}

fn content_node(times: &Times) -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let today = clock::day(app::clock());
   let week = (0..7).map(|back| time_on(times, today - back)).sum::<u64>();
   let overview = build::card(Some("Discord time"), Some(VIOLET))?;
   let tiles = build::row(0, Gap::Small)?;
   build::add(
      &tiles,
      build::stat(
         "Today",
         &tile_span(time_on(times, today)),
         Some("open today"),
         Some(VIOLET),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Last 7 days",
         &tile_span(week),
         Some("open this week"),
         Some(VIOLET),
      ),
   );
   overview.put(&tiles, None);
   build::add(
      &overview,
      build::text(
         &format!(
            "Counting since {}. This counts the time Discord is open and which place is on screen, even when the window is in the background, not whether you are looking at it.",
            clock::short_date(times.since)
         ),
         Lettering::Quiet,
      ),
   );
   column.put(&overview, None);
   let days = build::card(Some("Last 7 days"), Some(BLUE))?;
   let day_tiles = build::row(0, Gap::Small)?;
   for back in 0..7 {
      let ms = time_on(times, today - back);
      build::add(
         &day_tiles,
         build::stat(
            &day_label(today - back, back),
            &tile_span(ms),
            None,
            Some(BLUE),
         ),
      );
   }
   days.put(&day_tiles, None);
   column.put(&days, None);
   build::add(
      &column,
      spot_card(
         "Today",
         GREEN,
         today_list(times),
         "Nothing counted yet today.",
      ),
   );
   build::add(
      &column,
      spot_card(
         "Where you spend the most time",
         GOLD,
         top(&times.places),
         "There's nothing to count so far.",
      ),
   );
   let footer = build::row(0, Gap::Small)?;
   build::add(
      &footer,
      build::button(COPY_TEXT, "Copy it as text", ButtonLook::Second),
   );
   build::add(
      &footer,
      build::button(RESET, "Reset Discord time", ButtonLook::Danger),
   );
   column.put(&footer, None);
   Some(column)
}

fn refresh_page() {
   page::refresh(|| content_node(&with_times(|times| times.clone())));
}

fn open_stats() {
   if page::open("Discord time", PAGE_ROOT) {
      refresh_page();
   }
}

fn as_text(times: &Times) -> String {
   let mut lines = vec![
      format!(
         "Discord time, counting since {}",
         clock::short_date(times.since)
      ),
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
      screen::toast("All of it is still there");
      return;
   }
   with_times(|times| {
      *times = Times {
         since: app::clock(),
         ..Times::default()
      };
   });
   save_now();
   refresh_page();
   screen::toast("Discord time reset");
}

struct DiscordTime;

#[velacord_sdk::plugin(
   description: "Shows how long Discord is open each day and which servers and DMs are on screen, counting open time rather than attention",
   warning: "Saves which servers and DMs you spend time in on this PC",
   version: "1.1.2",
   author: "Velacord",
)]
impl Plugin for DiscordTime {
   async fn start() -> Result<(), String> {
      set_up_settings();
      Slash::new(
         "discordtime",
         "Shows how long Discord was open today and where",
      )
      .offer(COMMAND);
      with_times(|_| ());
      app::later(HOOK_LOOP, 0);
      Ok(())
   }

   async fn later(tag: u32, _id: u64) {
      if tag != HOOK_LOOP {
         return;
      }
      let mut last = app::clock();
      let mut ticks = 0u32;
      loop {
         app::sleep(POLL_MS).await;
         let at = app::clock();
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

   async fn pressed(key: String) {
      if key == "open" {
         save_now();
         open_stats();
      }
   }

   async fn changed(_key: String, _value: options::Value) {}

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open_stats();
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: velacord_sdk::Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => page::close(),
         (COPY_TEXT, Touch::Pressed) => {
            screen::copy(&as_text(&with_times(|times| times.clone())));
            screen::toast("Copied Discord time");
         },
         (RESET, Touch::Pressed) => reset().await,
         _ => {},
      }
   }
}
