mod clock;
mod kit;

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

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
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
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      ButtonStyle,
      Choice,
      Dialog,
      DialogSize,
      MenuAction,
      MenuTarget,
      Mounted,
      Space,
      TextStyle,
      add_menu_action,
      choose,
      open_dialog,
      open_page,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

const SERVERS_KEY: &str = "servers";
const VISITS_KEY: &str = "visits";
const MONTH_DAYS: i64 = 30;
const WEEK_DAYS: i64 = 7;
const PEOPLE_LIMIT: usize = 300;
const SERVER_LIMIT: usize = 100;
const ROOM_LIMIT: usize = 100;
const VISITS_PER_CHANNEL: usize = 50;
const VISIT_LIMIT: usize = 4000;
const VISIT_KEEP_MS: u64 = 86_400_000;
const RANK_LIMIT: usize = 25;
const TICK_MS: u32 = 60_000;
const LONGEST_GAP_MS: u64 = 180_000;
const SAVE_DELAY_MS: u32 = 10_000;
const VOICE: i64 = 2;
const STAGE: i64 = 13;

const HOOK_VOICE: u32 = 1;
const HOOK_BATCH: u32 = 2;
const HOOK_PASSIVE: u32 = 3;
const HOOK_READY: u32 = 4;
const HOOK_SEED: u32 = 5;
const HOOK_GUILD_GONE: u32 = 6;
const HOOK_CHANNEL: u32 = 7;
const HOOK_CHANNEL_GONE: u32 = 8;
const HOOK_SAVE: u32 = 9;
const HOOK_TICK: u32 = 10;
const MENU_SERVER: u32 = 20;
const MENU_CHANNEL: u32 = 21;
const PAGE_ROOT: u32 = 30;
const FORGET: u32 = 31;
const DIALOG_ROOT: u32 = 40;

const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x5B_8DEF;
const GOLD: u32 = 0xF0_B232;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct DaySeconds {
   day:     i64,
   seconds: u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Person {
   user: u64,
   #[json(default)]
   name: String,
   days: Vec<DaySeconds>,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Room {
   channel: u64,
   days:    Vec<DaySeconds>,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Server {
   guild:   u64,
   last_at: u64,
   people:  Vec<Person>,
   rooms:   Vec<Room>,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Visit {
   channel: u64,
   user:    u64,
   #[json(default)]
   name:    String,
   joined:  u64,
   seen:    u64,
   left:    u64,
   #[json(default)]
   from:    u64,
   #[json(default)]
   to:      u64,
}

#[derive(Clone, Copy)]
struct Live {
   guild:   u64,
   channel: u64,
   since:   u64,
}

struct Page {
   _mounted: Mounted,
   guild:    u64,
}

#[derive(Default)]
struct State {
   hooks:          Vec<Subscription>,
   menus:          Vec<Action>,
   live:           HashMap<u64, Live>,
   seeded:         HashSet<u64>,
   voice_channels: HashSet<u64>,
   names:          HashMap<u64, String>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static SERVERS: RefCell<Option<Vec<Server>>> = const { RefCell::new(None) };
   static VISITS: RefCell<Option<Vec<Visit>>> = const { RefCell::new(None) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static DIALOG: RefCell<Option<Mounted>> = const { RefCell::new(None) };
}

fn id(json: &Value, key: &str) -> Option<u64> {
   json.get(key)?.unsigned()
}

fn text(json: &Value, key: &str) -> Option<String> {
   json.get(key)?.text().filter(|text| !text.is_empty())
}

fn with_servers<R>(work: impl FnOnce(&mut Vec<Server>) -> R) -> R {
   SERVERS.with_borrow_mut(|servers| {
      let list = servers.get_or_insert_with(|| {
         storage::get(SERVERS_KEY)
            .and_then(|text| Vec::<Server>::parse(&text))
            .unwrap_or_default()
      });
      work(list)
   })
}

fn with_visits<R>(work: impl FnOnce(&mut Vec<Visit>) -> R) -> R {
   VISITS.with_borrow_mut(|visits| {
      let list = visits.get_or_insert_with(|| {
         storage::get(VISITS_KEY)
            .and_then(|text| Vec::<Visit>::parse(&text))
            .unwrap_or_default()
      });
      work(list)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
   }
}

async fn save_later() {
   sleep(SAVE_DELAY_MS).await;
   SAVING.set(false);
   save_now();
}

fn prune_days(days: &mut Vec<DaySeconds>, today: i64) {
   days.retain(|entry| entry.day > today - MONTH_DAYS);
}

fn total_since(days: &[DaySeconds], today: i64, span: i64) -> u64 {
   days
      .iter()
      .filter(|entry| entry.day > today - span)
      .map(|entry| entry.seconds)
      .sum()
}

fn prune_visits(visits: &mut Vec<Visit>, at: u64) {
   visits.retain(|visit| {
      let last = visit.left.max(visit.joined).max(visit.seen);
      at.saturating_sub(last) < VISIT_KEEP_MS
   });
   if visits.len() > VISIT_LIMIT {
      let extra = visits.len() - VISIT_LIMIT;
      visits.drain(..extra);
   }
}

fn save_now() {
   let today = clock::day(now());
   let servers = with_servers(|servers| {
      for server in servers.iter_mut() {
         for person in &mut server.people {
            prune_days(&mut person.days, today);
         }
         server.people.retain(|person| !person.days.is_empty());
         for room in &mut server.rooms {
            prune_days(&mut room.days, today);
         }
         server.rooms.retain(|room| !room.days.is_empty());
      }
      servers.retain(|server| !server.people.is_empty());
      servers.to_json()
   });
   let visits = with_visits(|visits| {
      prune_visits(visits, now());
      visits.to_json()
   });
   for (key, json) in [(SERVERS_KEY, servers), (VISITS_KEY, visits)] {
      if let Err(err) = storage::set(key, &json) {
         write(Level::Warn, &format!("saving {key}: {}", err.name()));
         toast("Couldn't save voice activity");
         return;
      }
   }
}

fn add_seconds(days: &mut Vec<DaySeconds>, today: i64, seconds: u64) {
   match days.iter_mut().find(|entry| entry.day == today) {
      Some(entry) => entry.seconds += seconds,
      None => {
         days.push(DaySeconds {
            day: today,
            seconds,
         });
      },
   }
   prune_days(days, today);
}

fn credit(user: u64, live: Live, until: u64) {
   let gone = until.saturating_sub(live.since);
   if gone == 0 || gone > LONGEST_GAP_MS {
      return;
   }
   let seconds = gone / 1000;
   if seconds == 0 {
      return;
   }
   let today = clock::day(until);
   let name = STATE.with_borrow(|state| state.names.get(&user).cloned());
   with_servers(|servers| {
      let at = match servers.iter().position(|server| server.guild == live.guild) {
         Some(found) => found,
         None => {
            if servers.len() >= SERVER_LIMIT
               && let Some(oldest) = servers
                  .iter()
                  .enumerate()
                  .min_by_key(|(_, server)| server.last_at)
                  .map(|(index, _)| index)
            {
               servers.remove(oldest);
            }
            servers.push(Server {
               guild: live.guild,
               ..Server::default()
            });
            servers.len() - 1
         },
      };
      let server = &mut servers[at];
      server.last_at = until;
      let person_at = match server.people.iter().position(|person| person.user == user) {
         Some(found) => found,
         None => {
            if server.people.len() >= PEOPLE_LIMIT
               && let Some(smallest) = server
                  .people
                  .iter()
                  .enumerate()
                  .min_by_key(|(_, person)| total_since(&person.days, today, MONTH_DAYS))
                  .map(|(index, _)| index)
            {
               server.people.remove(smallest);
            }
            server.people.push(Person {
               user,
               ..Person::default()
            });
            server.people.len() - 1
         },
      };
      let person = &mut server.people[person_at];
      if let Some(name) = name {
         person.name = name;
      }
      add_seconds(&mut person.days, today, seconds);
      let room_at = match server.rooms.iter().position(|room| room.channel == live.channel) {
         Some(found) => found,
         None => {
            if server.rooms.len() >= ROOM_LIMIT
               && let Some(smallest) = server
                  .rooms
                  .iter()
                  .enumerate()
                  .min_by_key(|(_, room)| total_since(&room.days, today, MONTH_DAYS))
                  .map(|(index, _)| index)
            {
               server.rooms.remove(smallest);
            }
            server.rooms.push(Room {
               channel: live.channel,
               days:    Vec::new(),
            });
            server.rooms.len() - 1
         },
      };
      add_seconds(&mut server.rooms[room_at].days, today, seconds);
   });
   save_soon();
}

fn tick() {
   let at = now();
   let live = STATE.with_borrow_mut(|state| {
      let copy = state
         .live
         .iter()
         .map(|(user, live)| (*user, *live))
         .collect::<Vec<_>>();
      for live in state.live.values_mut() {
         live.since = at;
      }
      copy
   });
   for (user, live) in live {
      credit(user, live, at);
   }
}

fn remember_name(user: u64, json: &Value) {
   let name = json.get("member").and_then(|member| {
      text(&member, "nick").or_else(|| {
         member
            .get("user")
            .and_then(|user| text(&user, "global_name").or_else(|| text(&user, "username")))
      })
   });
   if let Some(name) = name {
      STATE.with_borrow_mut(|state| {
         state.names.insert(user, name);
      });
   }
}

fn open_visit(channel: u64, user: u64, at: u64, from: u64) {
   let name = STATE.with_borrow(|state| state.names.get(&user).cloned().unwrap_or_default());
   with_visits(|visits| {
      visits.push(Visit {
         channel,
         user,
         name,
         joined: at,
         seen: at,
         left: 0,
         from,
         to: 0,
      });
      let in_channel = visits.iter().filter(|visit| visit.channel == channel).count();
      if in_channel > VISITS_PER_CHANNEL
         && let Some(oldest) = visits.iter().position(|visit| visit.channel == channel)
      {
         visits.remove(oldest);
      }
      prune_visits(visits, at);
   });
}

fn close_visit(channel: u64, user: u64, at: u64, seen: u64, to: u64) {
   let name = STATE.with_borrow(|state| state.names.get(&user).cloned().unwrap_or_default());
   with_visits(|visits| {
      let open = visits
         .iter_mut()
         .rev()
         .find(|visit| visit.channel == channel && visit.user == user && visit.left == 0);
      match open {
         Some(visit) => {
            visit.left = at;
            visit.to = to;
         },
         None => {
            visits.push(Visit {
               channel,
               user,
               name,
               joined: 0,
               seen,
               left: at,
               from: 0,
               to,
            });
            let in_channel = visits.iter().filter(|visit| visit.channel == channel).count();
            if in_channel > VISITS_PER_CHANNEL
               && let Some(oldest) = visits.iter().position(|visit| visit.channel == channel)
            {
               visits.remove(oldest);
            }
         },
      }
   });
}

fn apply(user: u64, guild: Option<u64>, channel: Option<u64>, seeding: bool) {
   let at = now();
   let Some(guild) = guild else {
      if let Some(before) = STATE.with_borrow_mut(|state| state.live.remove(&user)) {
         credit(user, before, at);
      }
      return;
   };
   let (before, known_guild) = STATE.with_borrow_mut(|state| {
      if let Some(channel) = channel {
         state.voice_channels.insert(channel);
      }
      let before = match channel {
         Some(channel) => {
            let kept = state.live.get(&user).filter(|live| live.channel == channel).copied();
            if kept.is_some() {
               return (None, true);
            }
            state.live.insert(user, Live {
               guild,
               channel,
               since: at,
            })
         },
         None => state.live.remove(&user),
      };
      (Some(before), state.seeded.contains(&guild))
   });
   let Some(before) = before else {
      return;
   };
   if let Some(before) = before {
      credit(user, before, at);
   }
   if seeding {
      return;
   }
   match (before, channel) {
      (None, Some(channel)) => {
         if known_guild {
            open_visit(channel, user, at, 0);
         }
      },
      (Some(before), None) => close_visit(before.channel, user, at, before.since, 0),
      (Some(before), Some(channel)) => {
         close_visit(before.channel, user, at, before.since, channel);
         open_visit(channel, user, at, before.channel);
      },
      (None, None) => {},
   }
   save_soon();
}

fn collect(json: &Value, guild: Option<u64>, found: &mut Vec<(Value, Option<u64>)>) {
   match json.kind() {
      JsonKind::Array => {
         for item in json.items() {
            collect(&item, guild, found);
         }
      },
      JsonKind::Object => {
         let guild = id(json, "guild_id").or(guild);
         if json.get("user_id").is_some() {
            if let Some(copy) = Value::parse(&json.to_text()) {
               found.push((copy, guild));
            }
            return;
         }
         let inner = id(json, "id").or(guild);
         for key in ["voice_states", "guilds"] {
            if let Some(list) = json.get(key) {
               collect(&list, if key == "guilds" { None } else { inner }, found);
            }
         }
      },
      _ => {},
   }
}

fn learn_channels(json: &Value) {
   let mut voice = Vec::new();
   let mut others = Vec::new();
   let mut look = |channel: &Value| {
      if let Some(channel_id) = id(channel, "id") {
         match channel.get("type").and_then(|kind| kind.integer()) {
            Some(VOICE | STAGE) => voice.push(channel_id),
            Some(_) => others.push(channel_id),
            None => {},
         }
      }
   };
   if json.get("type").is_some() && json.get("channels").is_none() {
      look(json);
   }
   for guild in json
      .get("guilds")
      .map(|guilds| guilds.items())
      .unwrap_or_default()
      .iter()
      .chain(std::iter::once(json))
   {
      for channel in guild.get("channels").map(|list| list.items()).unwrap_or_default() {
         look(&channel);
      }
   }
   STATE.with_borrow_mut(|state| {
      for channel in others {
         state.voice_channels.remove(&channel);
      }
      state.voice_channels.extend(voice);
   });
}

fn seed(json: &Value) {
   let mut guilds = Vec::new();
   if let Some(list) = json.get("guilds") {
      guilds.extend(list.items().iter().filter_map(|guild| id(guild, "id")));
   } else if let Some(guild) = id(json, "id") {
      guilds.push(guild);
   }
   let mut found = Vec::new();
   collect(json, None, &mut found);
   for (state, guild) in &found {
      if let Some(user) = id(state, "user_id") {
         remember_name(user, state);
         apply(user, *guild, id(state, "channel_id"), true);
      }
   }
   STATE.with_borrow_mut(|state| state.seeded.extend(guilds));
   learn_channels(json);
}

fn handle(json: &Value, guild: Option<u64>) {
   let Some(user) = id(json, "user_id") else {
      return;
   };
   remember_name(user, json);
   apply(user, guild, id(json, "channel_id"), false);
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

async fn first_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   match sql(query.to_owned(), args).await {
      Ok(found) => found.rows.into_iter().next().unwrap_or_default(),
      Err(err) => {
         write(Level::Debug, &format!("reading the cache: {err}"));
         Vec::new()
      },
   }
}

async fn user_name(user: u64) -> String {
   if let Some(name) = STATE.with_borrow(|state| state.names.get(&user).cloned()) {
      return name;
   }
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
   )
   .await;
   match cell_text(row.first()).or_else(|| cell_text(row.get(1))) {
      Some(name) => {
         STATE.with_borrow_mut(|state| state.names.insert(user, name.clone()));
         name
      },
      None => "Someone".to_owned(),
   }
}

async fn channel_name(channel: u64) -> Option<String> {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1",
      vec![format!("%:{channel:020}")],
   )
   .await;
   cell_text(row.first())
}

async fn guild_name(guild: u64) -> Option<String> {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name') FROM guilds WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}")],
   )
   .await;
   cell_text(row.first()).or_else(|| cell_text(row.get(1)))
}

async fn load_voice_channels() {
   let rows = match sql(
      "SELECT k FROM channels WHERE json_extract(CAST(v AS TEXT), '$.type') IN (2, 13)".to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Info, &format!("voice channels from the cache: {err}"));
         return;
      },
   };
   let found = rows
      .rows
      .iter()
      .filter_map(|row| cell_text(row.first())?.rsplit(':').next()?.parse::<u64>().ok())
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.voice_channels.extend(found));
}

fn hours(seconds: u64) -> String {
   if seconds < 3600 {
      return format!("{} min", seconds / 60);
   }
   let tenths = seconds * 10 / 3600;
   format!("{}.{} h", tenths / 10, tenths % 10)
}

fn server_copy(guild: u64) -> Option<Server> {
   with_servers(|servers| servers.iter().find(|server| server.guild == guild).cloned())
}

async fn page_node(guild: u64) -> Option<velacord::plugin::ui::Node> {
   tick();
   let today = clock::day(now());
   let server = server_copy(guild).unwrap_or_default();
   let mut people = server
      .people
      .iter()
      .map(|person| {
         (
            person.clone(),
            total_since(&person.days, today, WEEK_DAYS),
            total_since(&person.days, today, MONTH_DAYS),
         )
      })
      .filter(|(_, _, month)| *month >= 60)
      .collect::<Vec<_>>();
   people.sort_by_key(|(person, week, month)| std::cmp::Reverse((*week, *month, person.user)));
   let week_total = people.iter().map(|(_, week, _)| *week).sum::<u64>();
   let busiest = server
      .rooms
      .iter()
      .map(|room| (room.channel, total_since(&room.days, today, WEEK_DAYS)))
      .filter(|(_, seconds)| *seconds >= 60)
      .max_by_key(|(_, seconds)| *seconds);
   let busiest_label = match busiest {
      Some((channel, _)) => channel_name(channel).await.unwrap_or_else(|| "A voice channel".to_owned()),
      None => "\u{2014}".to_owned(),
   };
   let column = kit::column(0, Space::Md)?;
   kit::add(
      &column,
      kit::text(
         "Counts only while your Discord is open, starting from the moment Velacord first saw someone in voice.",
         TextStyle::Muted,
      ),
   );
   let tiles = kit::row(0, Space::Sm)?;
   kit::add(
      &tiles,
      kit::stat("Voice hours 7 days", &hours(week_total), Some("everyone together"), Some(VIOLET)),
   );
   kit::add(
      &tiles,
      kit::stat(
         "People",
         &people.len().to_string(),
         Some("in voice in the last 30 days"),
         Some(BLUE),
      ),
   );
   kit::add(
      &tiles,
      kit::stat(
         "Busiest channel",
         &busiest_label,
         busiest.map(|(_, seconds)| format!("{} in 7 days", hours(seconds))).as_deref(),
         Some(GREEN),
      ),
   );
   column.insert(&tiles, None);
   kit::add(&column, kit::text("Most time in voice", TextStyle::Heading));
   if people.is_empty() {
      kit::add(
         &column,
         kit::text(
            "Nothing counted yet. The leaderboard fills in as people spend time in this server's voice channels.",
            TextStyle::Muted,
         ),
      );
   }
   let board = kit::column(0, Space::Sm)?;
   for (rank, (person, week, month)) in people.iter().take(RANK_LIMIT).enumerate() {
      let name = if person.name.is_empty() {
         user_name(person.user).await
      } else {
         person.name.clone()
      };
      let Some(line) = kit::row(0, Space::Sm) else {
         continue;
      };
      let place = format!("{}.", rank + 1);
      match rank {
         0 => kit::add(&line, kit::tinted(&place, TextStyle::Body, GOLD)),
         _ => kit::add(&line, kit::text(&place, TextStyle::Muted)),
      }
      kit::add(&line, kit::text(&name, TextStyle::Body));
      kit::add(
         &line,
         kit::text(
            &format!("{} in 7 days \u{b7} {} in 30 days", hours(*week), hours(*month)),
            TextStyle::Muted,
         ),
      );
      board.insert(&line, None);
   }
   column.insert(&board, None);
   kit::add(&column, kit::divider());
   kit::add(
      &column,
      kit::button(FORGET, "Delete voice stats for this server", ButtonStyle::Danger),
   );
   Some(column)
}

async fn open_leaderboard(guild: u64) {
   PAGE.set(None);
   let title = match guild_name(guild).await {
      Some(name) => format!("Voice leaderboard \u{b7} {name}"),
      None => "Voice leaderboard".to_owned(),
   };
   let Some(content) = page_node(guild).await else {
      toast("Couldn't open the voice leaderboard");
      return;
   };
   let opened = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let body = kit::scroll()?;
      root.insert(&body, None);
      body.insert(&content, None);
      open_page(&title, &root).ok()
   })();
   match opened {
      Some(mounted) => {
         PAGE.set(Some(Page {
            _mounted: mounted,
            guild,
         }));
      },
      None => toast("Couldn't open the voice leaderboard"),
   }
}

async fn forget_server() {
   let Some(guild) = PAGE.with_borrow(|page| page.as_ref().map(|page| page.guild)) else {
      return;
   };
   let picked = choose(
      Some("Delete voice stats for this server?".to_owned()),
      Some("This deletes the voice time counted for everyone in this server.".to_owned()),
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
   with_servers(|servers| servers.retain(|server| server.guild != guild));
   save_now();
   PAGE.set(None);
   toast("Voice stats for this server deleted");
}

async fn visit_line(visit: &Visit, still_here: bool) -> (u64, String) {
   let name = if visit.name.is_empty() {
      user_name(visit.user).await
   } else {
      visit.name.clone()
   };
   let moved_to = if visit.to == 0 {
      String::new()
   } else {
      match channel_name(visit.to).await {
         Some(other) => format!(", then moved to {other}"),
         None => ", then moved to another channel".to_owned(),
      }
   };
   if visit.joined == 0 {
      let line = format!(
         "{} {name} left after at least {}{moved_to}",
         clock::time(visit.left),
         clock::span(visit.left.saturating_sub(visit.seen))
      );
      return (visit.left, line);
   }
   let came = if visit.from == 0 {
      "joined".to_owned()
   } else {
      match channel_name(visit.from).await {
         Some(other) => format!("came over from {other}"),
         None => "came over from another channel".to_owned(),
      }
   };
   let rest = if visit.left != 0 {
      format!(", stayed {}{moved_to}", clock::span(visit.left.saturating_sub(visit.joined)))
   } else if still_here {
      ", still here".to_owned()
   } else {
      String::new()
   };
   (visit.joined, format!("{} {name} {came}{rest}", clock::time(visit.joined)))
}

async fn open_visitors(channel: u64) {
   tick();
   let at = now();
   let visits = with_visits(|visits| {
      prune_visits(visits, at);
      visits
         .iter()
         .filter(|visit| visit.channel == channel)
         .cloned()
         .collect::<Vec<_>>()
   });
   let here = STATE.with_borrow(|state| {
      state
         .live
         .iter()
         .filter(|(_, live)| live.channel == channel)
         .map(|(user, live)| (*user, live.since))
         .collect::<Vec<_>>()
   });
   let mut lines = Vec::new();
   for visit in &visits {
      let still_here = visit.left == 0 && here.iter().any(|(user, _)| *user == visit.user);
      lines.push(visit_line(visit, still_here).await);
   }
   lines.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
   let mut early = Vec::new();
   for (user, since) in &here {
      let has_open = visits
         .iter()
         .any(|visit| visit.user == *user && visit.left == 0 && visit.joined != 0);
      if !has_open {
         early.push(format!(
            "{} has been here since at least {}",
            user_name(*user).await,
            clock::time(*since)
         ));
      }
   }
   let title = channel_name(channel).await;
   let opened = (|| {
      let root = kit::column(DIALOG_ROOT, Space::Sm)?;
      if lines.is_empty() && early.is_empty() {
         kit::add(
            &root,
            kit::text(
               "Nobody joined or left this channel in the last 24 hours while your Discord was open.",
               TextStyle::Muted,
            ),
         );
      }
      for line in &early {
         kit::add(&root, kit::text(line, TextStyle::Body));
      }
      for (_, line) in &lines {
         kit::add(&root, kit::text(line, TextStyle::Body));
      }
      kit::add(
         &root,
         kit::text(
            "Only the last 24 hours, and only while your Discord was open.",
            TextStyle::Muted,
         ),
      );
      open_dialog(
         &Dialog {
            title:    "Recent voice visitors".to_owned(),
            subtitle: title.clone(),
            size:     DialogSize::Medium,
         },
         &root,
         None,
      )
      .ok()
   })();
   match opened {
      Some(mounted) => DIALOG.set(Some(mounted)),
      None => toast("Couldn't show recent voice visitors"),
   }
}

fn menu_row(label: &str, icon: &str, conditional: bool) -> MenuAction {
   MenuAction {
      row: Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Mana(icon.to_owned())),
         danger: false,
      },
      priority: 0,
      conditional,
      children: Vec::new(),
   }
}

struct VoiceActivity;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Counts how long people spend in voice in your servers, with a leaderboard per server and a list of recent visitors per voice channel",
   warning: "Saves who was in voice in your servers and for how long, on this PC",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoiceActivity {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![
         subscribe(HOOK_VOICE, GatewayEvent::VoiceStateUpdate.name(), all)
            .map_err(|_| "This Discord version doesn't share voice updates with plugins".to_owned())?,
      ];
      for (hook, event) in [
         (HOOK_BATCH, GatewayEvent::VoiceStateUpdateBatch.name()),
         (HOOK_PASSIVE, GatewayEvent::PassiveUpdateV2.name()),
         (HOOK_READY, GatewayEvent::Ready.name()),
         (HOOK_SEED, GatewayEvent::ReadySupplemental.name()),
         (HOOK_SEED, GatewayEvent::GuildCreate.name()),
         (HOOK_GUILD_GONE, GatewayEvent::GuildDelete.name()),
         (HOOK_CHANNEL, GatewayEvent::ChannelCreate.name()),
         (HOOK_CHANNEL, GatewayEvent::ChannelUpdate.name()),
         (HOOK_CHANNEL_GONE, GatewayEvent::ChannelDelete.name()),
      ] {
         match subscribe(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("{event} is not followed: {err:?}")),
         }
      }
      let mut menus = Vec::new();
      for (tag, target, row) in [
         (MENU_SERVER, MenuTarget::Guild, menu_row("Voice leaderboard", "Headphones", false)),
         (MENU_CHANNEL, MenuTarget::Channel, menu_row("Recent voice visitors", "Headphones", true)),
      ] {
         match add_menu_action(tag, target, &row) {
            Ok(action) => menus.push(action),
            Err(err) => write(Level::Info, &format!("no menu row: {}", err.name())),
         }
      }
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.menus = menus;
      });
      load_voice_channels().await;
      defer(HOOK_TICK, 0);
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      let json = payload.json();
      match tag {
         HOOK_VOICE => {
            let guild = id(&json, "guild_id");
            handle(&json, guild);
         },
         HOOK_BATCH => {
            let mut found = Vec::new();
            collect(&json, None, &mut found);
            for (state, guild) in &found {
               handle(state, *guild);
            }
         },
         HOOK_PASSIVE => {
            let guild = id(&json, "guild_id");
            for state in json
               .get("updated_voice_states")
               .map(|list| list.items())
               .unwrap_or_default()
            {
               handle(&state, guild);
            }
            for user in json
               .get("removed_voice_states")
               .map(|list| list.items())
               .unwrap_or_default()
               .iter()
               .filter_map(|user| user.unsigned())
            {
               let here = STATE.with_borrow(|state| {
                  state
                     .live
                     .get(&user)
                     .is_some_and(|live| Some(live.guild) == guild)
               });
               if here {
                  apply(user, guild, None, false);
               }
            }
         },
         HOOK_READY => {
            tick();
            STATE.with_borrow_mut(|state| {
               state.live.clear();
               state.seeded.clear();
            });
            seed(&json);
         },
         HOOK_SEED => seed(&json),
         HOOK_GUILD_GONE => {
            let gone = json.get("unavailable").and_then(|flag| flag.boolean()) != Some(true);
            if let Some(guild) = id(&json, "id").filter(|_| gone) {
               tick();
               STATE.with_borrow_mut(|state| {
                  state.live.retain(|_, live| live.guild != guild);
                  state.seeded.remove(&guild);
               });
            }
         },
         HOOK_CHANNEL => learn_channels(&json),
         HOOK_CHANNEL_GONE => {
            if let Some(channel) = id(&json, "id") {
               STATE.with_borrow_mut(|state| state.voice_channels.remove(&channel));
            }
         },
         _ => {},
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      match tag {
         HOOK_SAVE => save_later().await,
         HOOK_TICK => {
            loop {
               sleep(TICK_MS).await;
               tick();
            }
         },
         _ => {},
      }
   }

   fn menu_action_visible(tag: u32, _target: MenuTarget, id: u64) -> bool {
      match tag {
         MENU_CHANNEL => STATE.with_borrow(|state| state.voice_channels.contains(&id)),
         MENU_SERVER => true,
         _ => false,
      }
   }

   async fn menu_action(tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      match tag {
         MENU_SERVER => open_leaderboard(id).await,
         MENU_CHANNEL => open_visitors(id).await,
         _ => {},
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (DIALOG_ROOT, Event::Dismissed) => DIALOG.set(None),
         (FORGET, Event::Press) => forget_server().await,
         _ => {},
      }
   }
}
