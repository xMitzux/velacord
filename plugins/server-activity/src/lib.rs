mod clock;
use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Icon,
   Spot,
   ToJson,
   Tree,
   app,
   build,
   data,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   options::{
      self,
      Control,
      IdKind,
      IdRow,
      OptionRow,
   },
   past::{
      self,
      Cell,
   },
   screen::{
      self,
      Shown,
   },
   store,
   view::{
      Gap,
      Lettering,
      Node,
      Part,
      Progress,
      Touch,
   },
};

const KEY_PREFIX: &str = "server-";
const DAYS_KEPT: i64 = 14;
const CHANNEL_LIMIT: usize = 150;
const AUTHOR_LIMIT: usize = 200;
const AUTHOR_SLACK: usize = 60;
const TOP_LIMIT: usize = 10;
const SAVE_DELAY_MS: u32 = 10_000;
const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x5B_8DEF;
const ORANGE: u32 = 0xF0_B232;

const HOOK_MESSAGE: u32 = 1;
const HOOK_SAVE: u32 = 2;
const MENU: u32 = 3;
const PAGE_ROOT: u32 = 10;

const WEEKDAYS: [&str; 7] = [
   "Monday",
   "Tuesday",
   "Wednesday",
   "Thursday",
   "Friday",
   "Saturday",
   "Sunday",
];

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Count {
   id: u64,
   n:  u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Author {
   id:   u64,
   n:    u64,
   last: i64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct DayCount {
   day: i64,
   n:   u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Activity {
   started:  u64,
   channels: Vec<Count>,
   hours:    Vec<u64>,
   weekdays: Vec<u64>,
   authors:  Vec<Author>,
   days:     Vec<DayCount>,
}

struct Held {
   _hooks:  Vec<Listener>,
   _action: Option<Entry>,
}

thread_local! {
   static SKIPPED: RefCell<Option<HashSet<u64>>> = const { RefCell::new(None) };
   static ACTIVITY: RefCell<HashMap<u64, Activity>> = RefCell::default();
   static DIRTY: RefCell<HashSet<u64>> = RefCell::default();
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static PAGE: RefCell<Option<(Shown, Node)>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

fn load_skipped() -> HashSet<u64> {
   match options::read("servers") {
      options::Value::Text(text) => {
         text
            .split(|letter: char| letter == ',' || letter.is_whitespace())
            .filter_map(|part| part.trim().parse().ok())
            .collect()
      },
      _ => HashSet::new(),
   }
}

fn skipped(guild: u64) -> bool {
   SKIPPED.with_borrow_mut(|skipped| skipped.get_or_insert_with(load_skipped).contains(&guild))
}

fn define_settings() {
   options::show(&[
      OptionRow {
         key:     "servers".to_owned(),
         title:   "Servers to skip".to_owned(),
         about:   Some("Messages in these servers are not counted".to_owned()),
         control: Control::Line(String::new()),
      },
      OptionRow {
         key:     "wipe".to_owned(),
         title:   "Delete all activity data".to_owned(),
         about:   None,
         control: Control::Button(None),
      },
   ]);
   options::show_ids(&[IdRow {
      key:  "servers".to_owned(),
      kind: IdKind::Servers,
   }]);
}

fn storage_key(guild: u64) -> String {
   format!("{KEY_PREFIX}{guild}")
}

fn with_activity<R>(guild: u64, work: impl FnOnce(&mut Activity) -> R) -> R {
   ACTIVITY.with_borrow_mut(|all| {
      let activity = all.entry(guild).or_insert_with(|| {
         store::load::<Activity>(&storage_key(guild)).unwrap_or_else(|| {
            Activity {
               started: app::clock(),
               ..Activity::default()
            }
         })
      });
      activity.hours.resize(24, 0);
      activity.weekdays.resize(7, 0);
      work(activity)
   })
}

fn bump(list: &mut Vec<Count>, id: u64) {
   match list.iter_mut().find(|entry| entry.id == id) {
      Some(entry) => entry.n += 1,
      None => list.push(Count { id, n: 1 }),
   }
}

fn prune(activity: &mut Activity, today: i64) {
   activity.days.retain(|entry| entry.day > today - DAYS_KEPT);
   if activity.channels.len() > CHANNEL_LIMIT {
      activity
         .channels
         .sort_by(|left, right| right.n.cmp(&left.n));
      activity.channels.truncate(CHANNEL_LIMIT);
   }
   if activity.authors.len() > AUTHOR_LIMIT + AUTHOR_SLACK {
      activity.authors.sort_by(|left, right| {
         let recent = |author: &Author| author.last > today - 7;
         recent(right)
            .cmp(&recent(left))
            .then_with(|| right.n.cmp(&left.n))
      });
      activity.authors.truncate(AUTHOR_LIMIT);
   }
}

fn count(guild: u64, channel: u64, author: u64) {
   let at = app::clock();
   let today = clock::day(at);
   with_activity(guild, |activity| {
      bump(&mut activity.channels, channel);
      activity.hours[clock::hour(at).min(23)] += 1;
      activity.weekdays[clock::weekday(at).min(6)] += 1;
      match activity.authors.iter_mut().find(|entry| entry.id == author) {
         Some(entry) => {
            entry.n += 1;
            entry.last = today;
         },
         None => {
            activity.authors.push(Author {
               id:   author,
               n:    1,
               last: today,
            });
         },
      }
      match activity.days.iter_mut().find(|entry| entry.day == today) {
         Some(entry) => entry.n += 1,
         None => activity.days.push(DayCount { day: today, n: 1 }),
      }
      prune(activity, today);
   });
   DIRTY.with_borrow_mut(|dirty| dirty.insert(guild));
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
   }
}

fn save_dirty() {
   let dirty = DIRTY.with_borrow_mut(std::mem::take);
   for guild in dirty {
      let json = ACTIVITY.with_borrow(|all| all.get(&guild).map(ToJson::to_json));
      if let Some(json) = json
         && let Err(err) = store::write(&storage_key(guild), &json)
      {
         app::warn(&format!("server-activity: saving: {}", err.name()));
      }
   }
}

fn on_message(json: &Tree) {
   let Some(guild) = json
      .at("guild_id")
      .filter(|guild| guild.sort() != data::Kind::Nothing)
      .and_then(|guild| guild.as_id())
   else {
      return;
   };
   if skipped(guild)
      || json
         .at("webhook_id")
         .is_some_and(|hook| hook.sort() != data::Kind::Nothing)
   {
      return;
   }
   let (Some(channel), Some(author)) = (json.id("channel_id"), json.id("author/id")) else {
      return;
   };
   count(guild, channel, author);
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.trim().is_empty())
}

async fn first_row(query: &str, key: String) -> Vec<Cell> {
   past::ask(query.to_owned(), vec![key])
      .await
      .ok()
      .and_then(|rows| rows.rows.into_iter().next())
      .unwrap_or_default()
}

async fn server_name(guild: u64) -> String {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name') FROM guilds WHERE k = ? LIMIT 1",
      format!("{guild:020}"),
   )
   .await;
   cell_text(row.first())
      .or_else(|| cell_text(row.get(1)))
      .unwrap_or_else(|| "this server".to_owned())
}

async fn channel_name(guild: u64, channel: u64) -> String {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k = ? LIMIT 1",
      format!("{guild:020}:{channel:020}"),
   )
   .await;
   cell_text(row.first()).map_or_else(
      || "A channel that isn't loaded".to_owned(),
      |name| format!("#{name}"),
   )
}

async fn person_name(guild: u64, user: u64) -> String {
   let nick = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.nick') FROM members WHERE k = ? LIMIT 1",
      format!("{guild:020}:{user:020}"),
   )
   .await;
   if let Some(nick) = cell_text(nick.first()) {
      return nick;
   }
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1",
      format!("{user:020}"),
   )
   .await;
   cell_text(row.first())
      .or_else(|| cell_text(row.get(1)))
      .unwrap_or_else(|| "Someone who isn't loaded".to_owned())
}

fn messages_word(count: u64) -> String {
   if count == 1 {
      "1 message".to_owned()
   } else {
      format!("{count} messages")
   }
}

fn add_bar(card: &Node, label: &str, count: u64, most: u64) {
   let share = if most == 0 {
      0.0
   } else {
      count as f32 / most as f32
   };
   let line = format!("{label} \u{b7} {}", messages_word(count));
   build::add(card, build::text(&line, Lettering::Normal));
   let progress = Progress {
      done:  share.clamp(0.0, 1.0),
      label: line,
   };
   build::add(card, Node::new(0, &Part::Progress(progress)).ok());
}

fn ranked_card(title: &str, accent: u32, rows: &[(String, u64)]) -> Option<Node> {
   let card = build::card(Some(title), Some(accent))?;
   if rows.is_empty() {
      build::add(&card, build::text("Nothing counted yet.", Lettering::Quiet));
   }
   let most = rows.iter().map(|(_, count)| *count).max().unwrap_or(0);
   for (label, count) in rows {
      add_bar(&card, label, *count, most);
   }
   Some(card)
}

async fn page_content(guild: u64, server: &str) -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let has_data = ACTIVITY.with_borrow(|all| all.contains_key(&guild))
      || store::read(&storage_key(guild)).is_some();
   if !has_data {
      let text = if skipped(guild) {
         format!("{server} is in the servers to skip, so nothing is counted here.")
      } else {
         format!(
            "Nothing counted in {server} yet. Counting runs while Discord is open and starts with \
             the next message."
         )
      };
      build::add(&column, build::text(&text, Lettering::Quiet));
      return Some(column);
   }
   let activity = with_activity(guild, |activity| activity.clone());
   let today = clock::day(app::clock());
   let today_count = activity
      .days
      .iter()
      .filter(|entry| entry.day == today)
      .map(|entry| entry.n)
      .sum::<u64>();
   let week = activity
      .days
      .iter()
      .filter(|entry| entry.day > today - 7)
      .map(|entry| entry.n)
      .sum::<u64>();
   let active = activity
      .authors
      .iter()
      .filter(|author| author.last > today - 7)
      .count();
   let capped = activity.authors.len() >= AUTHOR_LIMIT && active >= AUTHOR_LIMIT;
   let busiest = activity
      .hours
      .iter()
      .enumerate()
      .filter(|(_, count)| **count > 0)
      .max_by_key(|(_, count)| **count)
      .map(|(hour, _)| hour);
   let mut intro = format!(
      "Counting started {} when the plugin was turned on. Only messages that arrive while \
       Discord is open are counted.",
      clock::date(activity.started)
   );
   if skipped(guild) {
      intro.push_str(" This server is in the servers to skip, so counting is paused.");
   }
   build::add(&column, build::text(&intro, Lettering::Quiet));
   let tiles = build::row(0, Gap::Small)?;
   build::add(
      &tiles,
      build::stat(
         "Messages today",
         &today_count.to_string(),
         None,
         Some(VIOLET),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Last 7 days",
         &week.to_string(),
         Some("messages"),
         Some(VIOLET),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Active people",
         &if capped {
            format!("{active}+")
         } else {
            active.to_string()
         },
         Some("in the last 7 days"),
         Some(GREEN),
      ),
   );
   let (busy_value, busy_hint) = match busiest {
      Some(hour) => {
         (
            format!("{hour:02}:00"),
            Some(format!("{hour:02}:00 to {:02}:00", (hour + 1) % 24)),
         )
      },
      None => ("\u{2014}".to_owned(), None),
   };
   build::add(
      &tiles,
      build::stat(
         "Busiest hour",
         &busy_value,
         busy_hint.as_deref(),
         Some(ORANGE),
      ),
   );
   column.put(&tiles, None);

   let mut channels = activity.channels.clone();
   channels.sort_by(|left, right| right.n.cmp(&left.n));
   let mut channel_rows = Vec::new();
   for entry in channels.iter().take(TOP_LIMIT) {
      channel_rows.push((channel_name(guild, entry.id).await, entry.n));
   }
   build::add(
      &column,
      ranked_card("Busiest channels", BLUE, &channel_rows),
   );

   let mut authors = activity.authors.clone();
   authors.sort_by(|left, right| right.n.cmp(&left.n));
   let mut people_rows = Vec::new();
   for author in authors.iter().take(TOP_LIMIT) {
      people_rows.push((person_name(guild, author.id).await, author.n));
   }
   build::add(
      &column,
      ranked_card("Most active people", GREEN, &people_rows),
   );

   let hour_rows = activity
      .hours
      .iter()
      .enumerate()
      .map(|(hour, count)| (format!("{hour:02}:00"), *count))
      .collect::<Vec<_>>();
   build::add(&column, ranked_card("By hour", ORANGE, &hour_rows));

   let day_rows = WEEKDAYS
      .iter()
      .zip(&activity.weekdays)
      .map(|(name, count)| ((*name).to_owned(), *count))
      .collect::<Vec<_>>();
   build::add(&column, ranked_card("By weekday", VIOLET, &day_rows));
   Some(column)
}

async fn open(guild: u64) {
   PAGE.set(None);
   let server = server_name(guild).await;
   let Some(content) = page_content(guild, &server).await else {
      screen::toast("Couldn't open server activity");
      return;
   };
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let body = build::scroll()?;
      body.put(&content, None);
      root.put(&body, None);
      let mounted = screen::open_page(&format!("Activity in {server}"), &root).ok()?;
      Some((mounted, root))
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => screen::toast("Couldn't open server activity"),
   }
}

async fn wipe() {
   let picked = screen::ask(
      Some("Delete all activity data?".to_owned()),
      Some("This deletes every count for every server. Counting starts again from now.".to_owned()),
      screen::risky_or_cancel("Delete"),
   )
   .await;
   if picked != Some(0) {
      screen::toast("Nothing was deleted");
      return;
   }
   ACTIVITY.with_borrow_mut(HashMap::clear);
   DIRTY.with_borrow_mut(HashSet::clear);
   for key in store::keys() {
      if key.starts_with(KEY_PREFIX) {
         store::forget(&key);
      }
   }
   PAGE.set(None);
   screen::toast("All activity data deleted");
}

struct ServerActivity;

#[velacord_sdk::plugin(
   description: "Adds a Server activity row to the server menu that shows the busiest channels, people and hours, counted while Discord is open",
   warning: "Saves how many messages people write in your servers on this PC, not the text",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ServerActivity {
   async fn start() -> Result<(), String> {
      define_settings();
      SKIPPED.set(Some(load_skipped()));
      let hook = events::listen(HOOK_MESSAGE, events::Event::MessageCreate, Only::ALL)?;
      let action = menus::add(MENU, On::Guild, &Row {
         face:       Choice {
            label:  "Server activity".to_owned(),
            icon:   Some(Icon::Named("Analytics".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      })
      .inspect_err(|err| app::note(&format!("server-activity: no menu row: {}", err.name())))
      .ok();
      HELD.set(Some(Held {
         _hooks:  vec![hook],
         _action: action,
      }));
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      on_message(payload);
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         app::sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_dirty();
      }
   }

   async fn changed(_key: String, _value: options::Value) {
      SKIPPED.set(Some(load_skipped()));
   }

   async fn pressed(key: String) {
      if key == "wipe" {
         wipe().await;
      }
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      open(id).await;
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if tag == PAGE_ROOT && matches!(event, Touch::Closed) {
         PAGE.set(None);
      }
   }
}
