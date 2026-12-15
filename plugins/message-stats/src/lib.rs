mod clock;
mod kit;
mod names;
mod page;

use std::cell::{
   Cell as Flag,
   RefCell,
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
      current_user,
      defer,
      local_offset,
      now,
      sleep,
   },
   json::{
      Kind as JsonKind,
      Value,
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
      copy,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

use crate::page::Page;

const DAY_LIMIT: i64 = 60;
const SERVER_LIMIT: usize = 300;
const CHANNEL_LIMIT: usize = 500;
const DAYS_SHOWN: i64 = 14;
const SERVERS_SHOWN: usize = 10;
const CHANNELS_SHOWN: usize = 10;
const HOURS_SHOWN: usize = 3;
const RECENT_LIMIT: usize = 200;
const SAVE_DELAY_MS: u32 = 5000;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

const HOOK_MESSAGE: u32 = 1;
const HOOK_SAVE: u32 = 2;
const COMMAND: u32 = 3;
const PAGE_ROOT: u32 = 10;
const COPY_TEXT: u32 = 11;
const RESET: u32 = 12;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct DayCount {
   #[json(rename = "d", default)]
   day:   i64,
   #[json(rename = "c", default)]
   count: u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Spot {
   #[json(rename = "i", default)]
   id:    u64,
   #[json(rename = "g", default)]
   guild: u64,
   #[json(rename = "n", default)]
   name:  String,
   #[json(rename = "c", default)]
   count: u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Stats {
   #[json(default)]
   since:    u64,
   #[json(default)]
   total:    u64,
   #[json(default)]
   words:    u64,
   #[json(default)]
   days:     Vec<DayCount>,
   #[json(default)]
   hours:    Vec<u64>,
   #[json(default)]
   servers:  Vec<Spot>,
   #[json(default)]
   channels: Vec<Spot>,
   #[json(default)]
   longest:  u64,
   #[json(default)]
   current:  u64,
   #[json(default)]
   last_day: i64,
}

struct Held {
   _hooks:   Vec<Subscription>,
   _command: Option<Command>,
}

thread_local! {
   static DATA: RefCell<Option<(u64, Stats)>> = const { RefCell::new(None) };
   static RECENT: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

fn storage_key(me: u64) -> String {
   format!("stats-{me}")
}

fn load_stats(me: u64) -> Stats {
   storage::get(&storage_key(me))
      .and_then(|text| Stats::parse(&text))
      .filter(|stats| stats.since > 0)
      .unwrap_or_else(|| {
         Stats {
            since: now(),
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
   let me = current_user()?;
   Some(with_stats(me, |stats| stats.clone()))
}

fn by_count(list: &mut [Spot]) {
   list.sort_by_key(|spot| std::cmp::Reverse(spot.count));
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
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
   if let Err(err) = storage::set(&storage_key(me), &json) {
      write(Level::Warn, &format!("message-stats: saving failed: {}", err.name()));
      toast("Couldn't save message stats");
   }
}

fn define_settings() {
   define(&[Spec {
      key:         "open".to_owned(),
      title:       "Open message stats".to_owned(),
      description: Some(
         "See how many messages you send per day, where and when. You can also type /messagestats".to_owned(),
      ),
      kind:        Kind::Button(None),
   }]);
}

fn id_of(value: Option<Value>) -> Option<u64> {
   value?.unsigned()
}

fn hour_of(at: u64) -> usize {
   let offset = i64::from(local_offset(at).unwrap_or(0)) * 1000;
   let local = i64::try_from(at).unwrap_or(0).saturating_add(offset);
   usize::try_from(local.rem_euclid(DAY_MS) / HOUR_MS).unwrap_or(0)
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

async fn on_message(json: &Value) {
   let Some(me) = current_user() else {
      return;
   };
   if json.get("author").and_then(|author| id_of(author.get("id"))) != Some(me) {
      return;
   }
   if json.get("type").and_then(|kind| kind.integer()).is_some_and(|kind| kind != 0 && kind != 19) {
      return;
   }
   let (Some(id), Some(channel)) = (id_of(json.get("id")), id_of(json.get("channel_id"))) else {
      return;
   };
   if seen_before(id) {
      return;
   }
   let guild = json
      .get("guild_id")
      .filter(|guild| guild.kind() != JsonKind::Null)
      .and_then(|guild| guild.unsigned())
      .unwrap_or(0);
   let at = (id >> 22) + DISCORD_EPOCH;
   let words = json
      .get("content")
      .and_then(|content| content.text())
      .map_or(0, |content| content.split_whitespace().count());
   let (known_channel, known_server) = with_stats(me, |stats| {
      (
         stats.channels.iter().any(|spot| spot.id == channel),
         stats.servers.iter().any(|spot| spot.id == guild),
      )
   });
   let channel_name = if known_channel {
      None
   } else {
      Some(names::chat_label(channel, Some(me)).await.1)
   };
   let server_name = if known_server {
      None
   } else if guild == 0 {
      Some("Direct messages".to_owned())
   } else {
      names::server_name(guild).await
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
      bump(&mut stats.channels, channel, guild, channel_name, CHANNEL_LIMIT);
      if today != stats.last_day {
         stats.current = if today == stats.last_day + 1 { stats.current + 1 } else { 1 };
         if today > stats.last_day {
            stats.last_day = today;
         }
         stats.longest = stats.longest.max(stats.current);
      }
   });
   save_soon();
   refresh_page();
}

fn count_on(stats: &Stats, day: i64) -> u64 {
   stats.days.iter().filter(|entry| entry.day == day).map(|entry| entry.count).sum()
}

fn current_streak(stats: &Stats) -> u64 {
   if stats.last_day >= clock::day(now()) - 1 { stats.current } else { 0 }
}

fn messages(count: u64) -> String {
   page::plural(count, "message", "messages")
}

fn summary(stats: &Stats) -> String {
   let today = clock::day(now());
   let week = (0..7).map(|back| count_on(stats, today - back)).sum::<u64>();
   format!(
      "{} and {} in total. {} today, {} in the last 7 days.",
      messages(stats.total),
      page::plural(stats.words, "word", "words"),
      messages(count_on(stats, today)),
      messages(week)
   )
}

fn day_rows(stats: &Stats) -> Vec<(String, String)> {
   let today = clock::day(now());
   (0..DAYS_SHOWN)
      .map(|back| {
         let day = today - back;
         let label = match back {
            0 => "Today".to_owned(),
            1 => "Yesterday".to_owned(),
            _ => {
               let (year, month, day_of_month) = clock::civil(day);
               format!("{day_of_month} {} {year}", ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][month])
            },
         };
         (label, messages(count_on(stats, day)))
      })
      .collect()
}

fn hour_rows(stats: &Stats) -> Vec<(String, String)> {
   let mut hours = stats.hours.iter().copied().enumerate().filter(|(_, count)| *count > 0).collect::<Vec<_>>();
   hours.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
   hours
      .into_iter()
      .take(HOURS_SHOWN)
      .map(|(hour, count)| (format!("{hour:02}:00 to {:02}:00", (hour + 1) % 24), messages(count)))
      .collect()
}

fn top(list: &[Spot], shown: usize) -> Vec<Spot> {
   let mut sorted = list.to_vec();
   by_count(&mut sorted);
   sorted.truncate(shown);
   sorted
}

fn content_node(stats: &Stats) -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let today = clock::day(now());
   let week = (0..7).map(|back| count_on(stats, today - back)).sum::<u64>();
   let current = current_streak(stats);
   if let Some(overview) = kit::card(Some("Overview"), Some(page::VIOLET)) {
      page::tiles(&overview, &[
         (
            "Messages",
            page::count_or_dash(stats.total),
            Some(page::plural(stats.words, "word", "words")),
            Some(page::VIOLET),
         ),
         ("Today", page::count_or_dash(count_on(stats, today)), Some(messages(week) + " this week"), Some(page::BLUE)),
         (
            "Daily streak",
            if current == 0 { "\u{2014}".to_owned() } else { page::plural(current, "day", "days") },
            Some(if stats.longest == 0 {
               "no streak yet".to_owned()
            } else {
               format!("longest {}", page::plural(stats.longest, "day", "days"))
            }),
            Some(page::GREEN),
         ),
      ]);
      page::body(&overview, &summary(stats));
      page::muted(&overview, &format!("Counting since {}. Messages you send from any device count.", clock::date(stats.since)));
      column.insert(&overview, None);
   }
   page::listing(&column, "Last 14 days", None, "No messages yet.", &day_rows(stats));
   page::listing(&column, "Busiest hours", None, "No messages yet.", &hour_rows(stats));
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
   page::listing(&column, "Top channels", None, "No channels yet.", &channels);
   page::actions(&column, &[
      (COPY_TEXT, "Copy as text", ButtonStyle::Secondary),
      (RESET, "Reset message stats", ButtonStyle::Danger),
   ]);
   Some(column)
}

fn refresh_page() {
   if PAGE.with_borrow(Option::is_none) {
      return;
   }
   let Some(stats) = current_stats() else {
      return;
   };
   let Some(fresh) = content_node(&stats) else {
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
   if current_user().is_none() {
      toast("Message stats are not ready yet, try again in a moment");
      return;
   }
   match Page::open("Message stats", PAGE_ROOT) {
      Some(page) => {
         PAGE.set(Some(page));
         refresh_page();
      },
      None => toast("Couldn't open message stats"),
   }
}

fn as_text(stats: &Stats) -> String {
   let mut lines = vec![
      format!("Message stats, counting since {}", clock::date(stats.since)),
      summary(stats),
      format!(
         "Daily streak: longest {}, current {}",
         page::plural(stats.longest, "day", "days"),
         page::plural(current_streak(stats), "day", "days")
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
      toast("Nothing was deleted");
      return;
   }
   let Some(me) = current_user() else {
      return;
   };
   with_stats(me, |stats| {
      *stats = Stats {
         since: now(),
         ..Stats::default()
      };
   });
   save_now();
   refresh_page();
   toast("Message stats reset");
}

struct MessageStats;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Counts the messages you send per day, server, channel and hour, with your longest daily streak, on a stats page and with /messagestats",
   version: "1.1.1",
   author: "Velacord",
   warning: "Saves how many messages you send per day, hour, server and channel on this PC. The text is not saved",
)]
impl Plugin for MessageStats {
   async fn init() -> Result<(), String> {
      define_settings();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hook = subscribe(HOOK_MESSAGE, GatewayEvent::MessageCreate.name(), all)?;
      let command = register(COMMAND, "messagestats", "Shows how many messages you send, where and when", None)
         .inspect_err(|err| write(Level::Info, &format!("message-stats: no /messagestats: {err:?}")))
         .ok();
      HELD.set(Some(Held {
         _hooks: vec![hook],
         _command: command,
      }));
      if let Some(me) = current_user() {
         with_stats(me, |_| ());
      }
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      on_message(&payload.json()).await;
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn setting_pressed(key: String) {
      if key == "open" {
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
            if let Some(stats) = current_stats() {
               copy(&as_text(&stats));
               toast("Copied message stats");
            }
         },
         (RESET, Event::Press) => reset().await,
         _ => {},
      }
   }
}
