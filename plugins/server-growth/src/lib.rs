use velacord_sdk::{
   ToJson as _,
   build,
};
mod clock;
use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   app,
   options::{
      self,
      Control,
      OptionRow,
   },
   rest,
   screen::{
      self,
      Shown,
   },
   store,
   view::{
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

const SERVERS_KEY: &str = "servers";
const LAST_KEY: &str = "lastSnapshot";
const PAGE_SIZE: usize = 200;
const MOST_PAGES: usize = 10;
const DAYS_KEPT: i64 = 120;
const FIRST_DELAY_MS: u32 = 90_000;
const CHECK_EVERY_MS: u32 = 6 * 3_600_000;
const STALE_MS: u64 = 20 * 3_600_000;
const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const RED: u32 = 0xED_4245;

const TICK: u32 = 1;
const PAGE_ROOT: u32 = 10;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Point {
   #[json(name = "d")]
   day:     i64,
   #[json(name = "m")]
   members: u64,
   #[json(name = "o")]
   online:  u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Server {
   id:     u64,
   name:   String,
   points: Vec<Point>,
}

#[derive(Clone, Copy)]
struct Change {
   amount: i64,
   since:  i64,
   full:   bool,
}

thread_local! {
   static SERVERS: RefCell<Option<Vec<Server>>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<(Shown, Node)>> = const { RefCell::new(None) };
}

fn with_servers<R>(work: impl FnOnce(&mut Vec<Server>) -> R) -> R {
   SERVERS.with_borrow_mut(|servers| {
      let list =
         servers.get_or_insert_with(|| store::load::<Vec<Server>>(SERVERS_KEY).unwrap_or_default());
      work(list)
   })
}

fn last_snapshot() -> u64 {
   store::read(LAST_KEY)
      .and_then(|text| text.trim().parse().ok())
      .unwrap_or(0)
}

async fn fetch_counts() -> Result<Vec<(u64, String, u64, u64)>, String> {
   let mut found = Vec::new();
   let mut after = String::new();
   for _ in 0..MOST_PAGES {
      let response = rest::get(format!(
         "/users/@me/guilds?with_counts=true&limit={PAGE_SIZE}{after}"
      ))
      .await
      .map_err(|err| err.name().to_owned())?;
      if response.status == 429 {
         let seconds = response
            .body
            .tree()
            .and_then(|body| body.at("retry_after"))
            .and_then(|value| value.as_number())
            .filter(|seconds| seconds.is_finite())
            .unwrap_or(5.0)
            .clamp(1.0, 60.0);
         app::sleep((seconds * 1000.0) as u32 + 250).await;
         continue;
      }
      if response.status != 200 {
         return Err(format!("HTTP {}", response.status));
      }
      let page = response
         .body
         .tree()
         .ok_or("server list is not JSON")?
         .items();
      let mut last = None;
      for guild in &page {
         let Some(id) = guild.id("id") else {
            continue;
         };
         last = Some(id);
         let Some(members) = guild.id("approximate_member_count") else {
            continue;
         };
         let online = guild.id("approximate_presence_count").unwrap_or(0);
         let name = guild
            .text("name")
            .unwrap_or_else(|| "Unnamed server".to_owned());
         found.push((id, name, members, online));
      }
      match last {
         Some(last) if page.len() == PAGE_SIZE => after = format!("&after={last}"),
         _ => return Ok(found),
      }
   }
   Ok(found)
}

async fn snapshot() {
   let counts = match fetch_counts().await {
      Ok(counts) if !counts.is_empty() => counts,
      Ok(_) => return,
      Err(err) => {
         app::warn(&format!("server-growth: {err}"));
         return;
      },
   };
   let today = clock::day(app::clock());
   let json = with_servers(|servers| {
      let mut fresh = Vec::with_capacity(counts.len());
      for (id, name, members, online) in counts {
         let mut server = servers
            .iter()
            .position(|server| server.id == id)
            .map_or_else(
               || {
                  Server {
                     id,
                     ..Server::default()
                  }
               },
               |index| servers.swap_remove(index),
            );
         server.name = name;
         server
            .points
            .retain(|point| point.day > today - DAYS_KEPT && point.day != today);
         server.points.push(Point {
            day: today,
            members,
            online,
         });
         fresh.push(server);
      }
      *servers = fresh;
      servers.to_json()
   });
   if let Err(err) = store::write(SERVERS_KEY, &json) {
      app::warn(&format!("server-growth: saving: {}", err.name()));
      return;
   }
   if let Err(err) = store::write(LAST_KEY, &app::clock().to_string()) {
      app::warn(&format!("server-growth: saving time: {}", err.name()));
   }
}

async fn run_forever() {
   app::sleep(FIRST_DELAY_MS).await;
   loop {
      if app::clock().saturating_sub(last_snapshot()) >= STALE_MS {
         snapshot().await;
      }
      app::sleep(CHECK_EVERY_MS).await;
   }
}

fn change_over(server: &Server, days: i64) -> Option<Change> {
   let latest = server.points.last()?;
   let target = latest.day - days;
   let base = server
      .points
      .iter()
      .filter(|point| point.day <= target)
      .max_by_key(|point| point.day)
      .or_else(|| server.points.first().filter(|first| first.day < latest.day))?;
   Some(Change {
      amount: latest.members as i64 - base.members as i64,
      since:  base.day,
      full:   base.day <= target,
   })
}

fn signed(amount: i64) -> String {
   match amount.cmp(&0) {
      std::cmp::Ordering::Greater => format!("+{}", grouped(amount.unsigned_abs())),
      std::cmp::Ordering::Less => format!("\u{2212}{}", grouped(amount.unsigned_abs())),
      std::cmp::Ordering::Equal => "\u{b1}0".to_owned(),
   }
}

fn grouped(n: u64) -> String {
   if n < 1000 {
      return n.to_string();
   }
   format!("{},{:03}", grouped(n / 1000), n % 1000)
}

fn day_date(day: i64) -> String {
   let (year, month, day_of_month) = clock::civil(day);
   const MONTHS: [&str; 12] = [
      "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
   ];
   format!("{day_of_month} {} {year}", MONTHS[month.min(11)])
}

fn change_text(change: Option<Change>, days: i64) -> (String, String) {
   match change {
      Some(change) if change.full => (signed(change.amount), format!("in {days} days")),
      Some(change) => {
         (
            signed(change.amount),
            format!("since {}", day_date(change.since)),
         )
      },
      None => {
         (
            "\u{2014}".to_owned(),
            "known after the next snapshot".to_owned(),
         )
      },
   }
}

fn color_for(change: Option<Change>) -> Option<u32> {
   match change.map(|change| change.amount) {
      Some(amount) if amount > 0 => Some(GREEN),
      Some(amount) if amount < 0 => Some(RED),
      _ => None,
   }
}

fn server_card(server: &Server) -> Option<Node> {
   let latest = server.points.last()?;
   let week = change_over(server, 7);
   let month = change_over(server, 30);
   let card = build::card(None, None)?;
   let head = build::row(0, Gap::Small)?;
   build::add(&head, build::text(&server.name, Lettering::Normal));
   if let Some(color) = color_for(week) {
      let (value, _) = change_text(week, 7);
      build::add(&head, build::badge(&format!("{value} this week"), color));
   }
   card.put(&head, None);
   let share = if latest.members == 0 {
      0
   } else {
      latest.online * 100 / latest.members
   };
   let (week_value, week_hint) = change_text(week, 7);
   let (month_value, month_hint) = change_text(month, 30);
   build::add(
      &card,
      build::text(
         &format!(
            "{} members \u{b7} {share}% online \u{b7} {week_value} {week_hint} \u{b7} {month_value} {month_hint}",
            grouped(latest.members)
         ),
         Lettering::Quiet,
      ),
   );
   Some(card)
}

fn content() -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let mut servers = with_servers(|servers| servers.clone());
   if servers.is_empty() {
      build::add(
         &column,
         build::text(
            "No snapshot yet. The first one is taken about a minute and a half after Discord \
             starts, then about once a day.",
            Lettering::Quiet,
         ),
      );
      return Some(column);
   }
   let last = last_snapshot();
   build::add(
      &column,
      build::text(
         &format!(
            "Member counts are saved about once a day, for up to 120 days. Last snapshot: {}.",
            if last == 0 {
               "unknown".to_owned()
            } else {
               clock::stamp(last)
            }
         ),
         Lettering::Quiet,
      ),
   );
   let week_of = |server: &Server| change_over(server, 7).map(|change| change.amount);
   servers.sort_by(|left, right| {
      week_of(right)
         .unwrap_or(i64::MIN)
         .cmp(&week_of(left).unwrap_or(i64::MIN))
         .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
   });
   let growing = servers
      .iter()
      .filter_map(|server| Some((server, week_of(server)?)))
      .filter(|(_, amount)| *amount > 0)
      .max_by_key(|(_, amount)| *amount);
   let shrinking = servers
      .iter()
      .filter_map(|server| Some((server, week_of(server)?)))
      .filter(|(_, amount)| *amount < 0)
      .min_by_key(|(_, amount)| *amount);
   let tiles = build::row(0, Gap::Small)?;
   build::add(
      &tiles,
      build::stat(
         "Servers",
         &servers.len().to_string(),
         Some("you are in"),
         Some(VIOLET),
      ),
   );
   let leader = |found: Option<(&Server, i64)>| {
      found.map_or_else(
         || ("\u{2014}".to_owned(), None),
         |(server, amount)| {
            (
               server.name.clone(),
               Some(format!("{} in 7 days", signed(amount))),
            )
         },
      )
   };
   let (up_name, up_hint) = leader(growing);
   build::add(
      &tiles,
      build::stat("Fastest growing", &up_name, up_hint.as_deref(), Some(GREEN)),
   );
   let (down_name, down_hint) = leader(shrinking);
   build::add(
      &tiles,
      build::stat(
         "Fastest shrinking",
         &down_name,
         down_hint.as_deref(),
         Some(RED),
      ),
   );
   column.put(&tiles, None);
   for server in &servers {
      build::add(&column, server_card(server));
   }
   Some(column)
}

fn open() {
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let body = build::scroll()?;
      build::add(&body, content());
      root.put(&body, None);
      let mounted = screen::open_page("Server growth", &root).ok()?;
      Some((mounted, root))
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => screen::toast("Couldn't open server growth"),
   }
}

struct ServerGrowth;

#[velacord_sdk::plugin(
   description: "Saves the member count of your servers once a day and shows which ones grow or shrink",
   warning: "Saves the member count of your servers every day on this PC",
   version: "1.0.3",
   author: "Velacord",
   enabled: true,
)]
impl Plugin for ServerGrowth {
   async fn start() -> Result<(), String> {
      options::show(&[OptionRow {
         key:     "open".to_owned(),
         title:   "Open server growth".to_owned(),
         about:   None,
         control: Control::Button(None),
      }]);
      app::later(TICK, 0);
      Ok(())
   }

   async fn later(tag: u32, _id: u64) {
      if tag == TICK {
         run_forever().await;
      }
   }

   async fn pressed(key: String) {
      if key == "open" {
         open();
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if tag == PAGE_ROOT && matches!(event, Touch::Closed) {
         PAGE.set(None);
      }
   }
}
