use velacord_sdk::{
   Hold,
   ToJson as _,
   Tree,
   app,
   build,
   clock,
   clock::{
      Date,
      Moment,
   },
   commands,
   commands::{
      Call,
      Slash,
   },
   data,
   events,
   events::{
      Heard,
      Only,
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
      Node,
      Touch,
   },
   wording,
};

const DAY_LIMIT: i64 = 60;
const SERVER_LIMIT: usize = 300;
const CHANNEL_LIMIT: usize = 500;
const DAYS_SHOWN: i64 = 14;
const SERVERS_SHOWN: usize = 10;
const CHANNELS_SHOWN: usize = 10;
const HOURS_SHOWN: usize = 3;
const RECENT_LIMIT: usize = 200;
const SAVE_DELAY_MS: u32 = 5000;
const HOOK_MESSAGE: u32 = 1;
const HOOK_SAVE: u32 = 2;
const COMMAND: u32 = 3;
const PAGE_ROOT: u32 = 10;
const VIOLET: u32 = 0x7C_5CF6;
const BLUE: u32 = 0x5B_8DEF;
const GREEN: u32 = 0x57_F287;
const COPY_TEXT: u32 = 11;
const RESET: u32 = 12;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct DayCount {
   #[json(name = "d", usual)]
   day:   i64,
   #[json(name = "c", usual)]
   count: u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Spot {
   #[json(name = "i", usual)]
   id:    u64,
   #[json(name = "g", usual)]
   guild: u64,
   #[json(name = "n", usual)]
   name:  String,
   #[json(name = "c", usual)]
   count: u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Stats {
   #[json(usual)]
   since:    u64,
   #[json(usual)]
   total:    u64,
   #[json(usual)]
   words:    u64,
   #[json(usual)]
   days:     Vec<DayCount>,
   #[json(usual)]
   hours:    Vec<u64>,
   #[json(usual)]
   servers:  Vec<Spot>,
   #[json(usual)]
   channels: Vec<Spot>,
   #[json(usual)]
   longest:  u64,
   #[json(usual)]
   current:  u64,
   #[json(usual)]
   last_day: i64,
}

velacord_sdk::memory! {
   DATA: Option<(u64, Stats)>;
   RECENT: Vec<u64>;
   SAVING: Cell<bool>;
}

fn storage_key(me: u64) -> String {
   format!("stats-{me}")
}

fn load_stats(me: u64) -> Stats {
   store::load::<Stats>(&storage_key(me))
      .filter(|stats| stats.since > 0)
      .unwrap_or_else(|| {
         Stats {
            since: app::clock(),
            ..Stats::default()
         }
      })
}

fn with_stats<R>(me: u64, work: impl FnOnce(&mut Stats) -> R) -> R {
   let switched = DATA.with_borrow(|data| data.as_ref().is_some_and(|(owner, _)| *owner != me));
   if switched {
      save_now();
   }
   DATA.with_borrow_mut(|data| {
      if data.as_ref().is_none_or(|(owner, _)| *owner != me) {
         *data = Some((me, load_stats(me)));
      }
      let (_, stats) = data.as_mut().expect("loaded above");
      work(stats)
   })
}

fn current_stats() -> Option<Stats> {
   let me = app::me()?;
   Some(with_stats(me, |stats| stats.clone()))
}

fn by_count(list: &mut [Spot]) {
   list.sort_by_key(|spot| std::cmp::Reverse(spot.count));
}

fn write_shortly() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let Some((me, json)) = DATA.with_borrow_mut(|data| {
      let (me, stats) = data.as_mut()?;
      by_count(&mut stats.servers);
      stats.servers.truncate(SERVER_LIMIT);
      by_count(&mut stats.channels);
      stats.channels.truncate(CHANNEL_LIMIT);
      Some((*me, stats.to_json()))
   }) else {
      return;
   };
   if let Err(err) = store::write(&storage_key(me), &json) {
      app::warn(&format!("message-stats: saving failed: {}", err.name()));
      screen::toast("Couldn't save message stats");
   }
}

fn set_up_settings() {
   options::show(&[OptionRow::button([
      "open",
      "Open message stats",
      "See how many messages you send per day, where and when. You can also type /messagestats",
   ])]);
}

fn hour_of(at: u64) -> usize {
   Moment::here(at).hour()
}

fn seen_before(id: u64) -> bool {
   RECENT.with_borrow_mut(|recent| {
      if recent.contains(&id) {
         return true;
      }
      recent.push(id);
      if recent.len() > RECENT_LIMIT {
         recent.remove(0);
      }
      false
   })
}

fn bump(list: &mut Vec<Spot>, id: u64, guild: u64, name: Option<String>, limit: usize) {
   match list.iter_mut().find(|spot| spot.id == id) {
      Some(spot) => spot.count += 1,
      None => {
         if list.len() >= limit * 2 {
            by_count(list);
            list.truncate(limit);
         }
         list.push(Spot {
            id,
            guild,
            name: name.unwrap_or_else(|| "Unknown".to_owned()),
            count: 1,
         });
      },
   }
}

async fn on_message(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   if json.author() != Some(me) {
      return;
   }
   if json
      .whole("type")
      .is_some_and(|kind| kind != 0 && kind != 19)
   {
      return;
   }
   let (Some(id), Some(channel)) = (json.id("id"), json.channel()) else {
      return;
   };
   if seen_before(id) {
      return;
   }
   let guild = json
      .at("guild_id")
      .filter(|guild| guild.sort() != data::Kind::Nothing)
      .and_then(|guild| guild.as_id())
      .unwrap_or(0);
   let at = clock::made(id);
   let words = json
      .text("content")
      .map_or(0, |content| content.split_whitespace().count());
   let (known_channel, known_server) = with_stats(me, |stats| {
      (
         stats.channels.iter().any(|spot| spot.id == channel),
         stats.servers.iter().any(|spot| spot.id == guild),
      )
   });
   let name_of_channel = if known_channel {
      None
   } else {
      Some(names::chat(channel, Some(me)).await.1)
   };
   let server_name = if known_server {
      None
   } else if guild == 0 {
      Some("Direct messages".to_owned())
   } else {
      names::server(guild).await
   };
   let today = clock::day(at);
   let hour = hour_of(at);
   with_stats(me, |stats| {
      stats.total += 1;
      stats.words += u64::try_from(words).unwrap_or(0);
      match stats.days.iter_mut().find(|entry| entry.day == today) {
         Some(entry) => entry.count += 1,
         None => {
            stats.days.push(DayCount {
               day:   today,
               count: 1,
            });
         },
      }
      stats.days.retain(|entry| entry.day > today - DAY_LIMIT);
      if stats.hours.len() != 24 {
         stats.hours = vec![0; 24];
      }
      stats.hours[hour] += 1;
      bump(&mut stats.servers, guild, guild, server_name, SERVER_LIMIT);
      bump(
         &mut stats.channels,
         channel,
         guild,
         name_of_channel,
         CHANNEL_LIMIT,
      );
      if today != stats.last_day {
         stats.current = if today == stats.last_day + 1 {
            stats.current + 1
         } else {
            1
         };
         if today > stats.last_day {
            stats.last_day = today;
         }
         stats.longest = stats.longest.max(stats.current);
      }
   });
   write_shortly();
   refresh_page();
}

fn count_on(stats: &Stats, day: i64) -> u64 {
   stats
      .days
      .iter()
      .filter(|entry| entry.day == day)
      .map(|entry| entry.count)
      .sum()
}

fn current_streak(stats: &Stats) -> u64 {
   if stats.last_day >= clock::day(app::clock()) - 1 {
      stats.current
   } else {
      0
   }
}

fn messages(count: u64) -> String {
   wording::count(count, "message", "messages")
}

fn summary(stats: &Stats) -> String {
   let today = clock::day(app::clock());
   let week = (0..7)
      .map(|back| count_on(stats, today - back))
      .sum::<u64>();
   format!(
      "{} and {} in total. {} today, {} in the last 7 days.",
      messages(stats.total),
      wording::count(stats.words, "word", "words"),
      messages(count_on(stats, today)),
      messages(week)
   )
}

fn day_rows(stats: &Stats) -> Vec<(String, String)> {
   let today = clock::day(app::clock());
   (0..DAYS_SHOWN)
      .map(|back| {
         let day = today - back;
         let label = match back {
            0 => "Today".to_owned(),
            1 => "Yesterday".to_owned(),
            _ => Date::of(day).short(),
         };
         (label, messages(count_on(stats, day)))
      })
      .collect()
}

fn hour_rows(stats: &Stats) -> Vec<(String, String)> {
   let mut hours = stats
      .hours
      .iter()
      .copied()
      .enumerate()
      .filter(|(_, count)| *count > 0)
      .collect::<Vec<_>>();
   hours.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
   hours
      .into_iter()
      .take(HOURS_SHOWN)
      .map(|(hour, count)| {
         (
            format!("{hour:02}:00 to {:02}:00", (hour + 1) % 24),
            messages(count),
         )
      })
      .collect()
}

fn top(list: &[Spot], shown: usize) -> Vec<Spot> {
   let mut sorted = list.to_vec();
   by_count(&mut sorted);
   sorted.truncate(shown);
   sorted
}

fn content_node(stats: &Stats) -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let today = clock::day(app::clock());
   let week = (0..7)
      .map(|back| count_on(stats, today - back))
      .sum::<u64>();
   let current = current_streak(stats);
   if let Some(overview) = build::card(Some("Overview"), Some(VIOLET)) {
      page::tiles(&overview, &[
         (
            "Messages",
            wording::or_dash(stats.total),
            Some(wording::count(stats.words, "word", "words")),
            Some(VIOLET),
         ),
         (
            "Today",
            wording::or_dash(count_on(stats, today)),
            Some(messages(week) + " this week"),
            Some(BLUE),
         ),
         (
            "Daily streak",
            if current == 0 {
               "\u{2014}".to_owned()
            } else {
               wording::count(current, "day", "days")
            },
            Some(if stats.longest == 0 {
               "no streak yet".to_owned()
            } else {
               format!("longest {}", wording::count(stats.longest, "day", "days"))
            }),
            Some(GREEN),
         ),
      ]);
      page::plain(&overview, &summary(stats));
      page::quiet(
         &overview,
         &format!(
            "Counting since {}. Messages you send from any device count.",
            clock::short_date(stats.since)
         ),
      );
      column.put(&overview, None);
   }
   page::listing(
      &column,
      "Last 14 days",
      None,
      "No messages yet.",
      &day_rows(stats),
   );
   page::listing(
      &column,
      "Busiest hours",
      None,
      "No messages yet.",
      &hour_rows(stats),
   );
   let servers = top(&stats.servers, SERVERS_SHOWN)
      .into_iter()
      .map(|spot| (spot.name, messages(spot.count)))
      .collect::<Vec<_>>();
   page::listing(&column, "Top servers", None, "No servers yet.", &servers);
   let channels = top(&stats.channels, CHANNELS_SHOWN)
      .into_iter()
      .map(|spot| {
         let place = stats
            .servers
            .iter()
            .find(|server| server.id == spot.guild && spot.guild != 0)
            .map(|server| format!("{} · ", server.name))
            .unwrap_or_default();
         let detail = format!("{place}{}", messages(spot.count));
         (spot.name, detail)
      })
      .collect::<Vec<_>>();
   page::listing(
      &column,
      "Top channels",
      None,
      "There are no channels so far.",
      &channels,
   );
   page::actions(&column, &[
      (COPY_TEXT, "Copy it as text", ButtonLook::Second),
      (RESET, "Reset message stats", ButtonLook::Danger),
   ]);
   Some(column)
}

fn refresh_page() {
   page::refresh(|| content_node(&current_stats()?));
}

fn open_stats() {
   if app::me().is_none() {
      page::close();
      screen::toast("Message stats are not ready yet, try again in a moment");
   } else if page::open("Message stats", PAGE_ROOT) {
      refresh_page();
   }
}

fn as_text(stats: &Stats) -> String {
   let mut lines = vec![
      format!(
         "Message stats, counting since {}",
         clock::short_date(stats.since)
      ),
      summary(stats),
      format!(
         "Daily streak: longest {}, current {}",
         wording::count(stats.longest, "day", "days"),
         wording::count(current_streak(stats), "day", "days")
      ),
      String::new(),
   ];
   for (label, detail) in day_rows(stats) {
      lines.push(format!("{label}: {detail}"));
   }
   lines.push(String::new());
   for (label, detail) in hour_rows(stats) {
      lines.push(format!("{label}: {detail}"));
   }
   lines.push(String::new());
   for spot in top(&stats.servers, SERVERS_SHOWN) {
      lines.push(format!("{}: {}", spot.name, messages(spot.count)));
   }
   lines.push(String::new());
   for spot in top(&stats.channels, CHANNELS_SHOWN) {
      lines.push(format!("{}: {}", spot.name, messages(spot.count)));
   }
   lines.join("\n")
}

async fn reset() {
   if !page::confirm(
      "Reset message stats?",
      "This deletes every count and starts counting again from now.",
      "Reset",
   )
   .await
   {
      screen::toast("All of it is still there");
      return;
   }
   let Some(me) = app::me() else {
      return;
   };
   with_stats(me, |stats| {
      *stats = Stats {
         since: app::clock(),
         ..Stats::default()
      };
   });
   save_now();
   refresh_page();
   screen::toast("Message stats reset");
}

struct MessageStats;

#[velacord_sdk::plugin(
   description: "Counts the messages you send per day, server, channel and hour, with your longest daily streak, on a stats page and with /messagestats",
   version: "1.1.2",
   author: "Velacord",
   warning: "Saves how many messages you send per day, hour, server and channel on this PC. The text is not saved",
)]
impl Plugin for MessageStats {
   async fn start() -> Result<(), String> {
      set_up_settings();
      let all = Only::ALL;
      events::listen(HOOK_MESSAGE, events::Event::MessageCreate, all).hold()?;
      Slash::new(
         "messagestats",
         "Shows how many messages you send, where and when",
      )
      .offer(COMMAND);
      if let Some(me) = app::me() {
         with_stats(me, |_| ());
      }
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      on_message(payload).await;
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         app::sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn pressed(key: String) {
      if key == "open" {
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
            if let Some(stats) = current_stats() {
               screen::copy(&as_text(&stats));
               screen::toast("Copied message stats");
            }
         },
         (RESET, Touch::Pressed) => reset().await,
         _ => {},
      }
   }
}
