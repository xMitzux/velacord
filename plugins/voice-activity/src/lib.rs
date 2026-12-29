use velacord_sdk::{
   ToJson as _,
   build,
};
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
   Tree,
   app::{
      self,
      Level,
   },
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
   past::{
      self,
      Cell,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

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
   #[json(usual)]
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
   #[json(usual)]
   name:    String,
   joined:  u64,
   seen:    u64,
   left:    u64,
   #[json(usual)]
   from:    u64,
   #[json(usual)]
   to:      u64,
}

#[derive(Clone, Copy)]
struct Live {
   guild:   u64,
   channel: u64,
   since:   u64,
}

struct Page {
   _mounted: Shown,
   guild:    u64,
}

#[derive(Default)]
struct State {
   hooks:          Vec<Listener>,
   menus:          Vec<Entry>,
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
   static DIALOG: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn id(json: &Tree, key: &str) -> Option<u64> {
   json.field(key)?.as_id()
}

fn text(json: &Tree, key: &str) -> Option<String> {
   json.field(key)?.as_text().filter(|text| !text.is_empty())
}

fn with_servers<R>(work: impl FnOnce(&mut Vec<Server>) -> R) -> R {
   SERVERS.with_borrow_mut(|servers| {
      let list =
         servers.get_or_insert_with(|| store::load::<Vec<Server>>(SERVERS_KEY).unwrap_or_default());
      work(list)
   })
}

fn with_visits<R>(work: impl FnOnce(&mut Vec<Visit>) -> R) -> R {
   VISITS.with_borrow_mut(|visits| {
      let list =
         visits.get_or_insert_with(|| store::load::<Vec<Visit>>(VISITS_KEY).unwrap_or_default());
      work(list)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
   }
}

async fn save_later() {
   app::sleep(SAVE_DELAY_MS).await;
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
   let today = clock::day(app::clock());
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
      prune_visits(visits, app::clock());
      visits.to_json()
   });
   for (key, json) in [(SERVERS_KEY, servers), (VISITS_KEY, visits)] {
      if let Err(err) = store::write(key, &json) {
         app::warn(&format!("saving {key}: {}", err.name()));
         screen::toast("Couldn't save voice activity");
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
      let room_at = match server
         .rooms
         .iter()
         .position(|room| room.channel == live.channel)
      {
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
   let at = app::clock();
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

fn remember_name(user: u64, json: &Tree) {
   let name = json.at("member").and_then(|member| {
      text(&member, "nick").or_else(|| {
         member
            .at("user")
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
      let in_channel = visits
         .iter()
         .filter(|visit| visit.channel == channel)
         .count();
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
            let in_channel = visits
               .iter()
               .filter(|visit| visit.channel == channel)
               .count();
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
   let at = app::clock();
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
            let kept = state
               .live
               .get(&user)
               .filter(|live| live.channel == channel)
               .copied();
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

fn collect(json: &Tree, guild: Option<u64>, found: &mut Vec<(Tree, Option<u64>)>) {
   match json.sort() {
      data::Kind::List => {
         for item in json.items() {
            collect(&item, guild, found);
         }
      },
      data::Kind::Object => {
         let guild = id(json, "guild_id").or(guild);
         if json.at("user_id").is_some() {
            if let Some(state) = json.at("") {
               found.push((state, guild));
            }
            return;
         }
         let inner = id(json, "id").or(guild);
         for key in ["voice_states", "guilds"] {
            if let Some(list) = json.field(key) {
               collect(&list, if key == "guilds" { None } else { inner }, found);
            }
         }
      },
      _ => {},
   }
}

fn learn_channels(json: &Tree) {
   let mut voice = Vec::new();
   let mut others = Vec::new();
   let mut look = |channel: &Tree| {
      if let Some(channel_id) = id(channel, "id") {
         match channel.whole("type") {
            Some(VOICE | STAGE) => voice.push(channel_id),
            Some(_) => others.push(channel_id),
            None => {},
         }
      }
   };
   if json.at("type").is_some() && json.at("channels").is_none() {
      look(json);
   }
   for guild in json.list("guilds").iter().chain(std::iter::once(json)) {
      for channel in guild.list("channels") {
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

fn seed(json: &Tree) {
   let mut guilds = Vec::new();
   if let Some(list) = json.at("guilds") {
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

fn handle(json: &Tree, guild: Option<u64>) {
   let Some(user) = id(json, "user_id") else {
      return;
   };
   remember_name(user, json);
   apply(user, guild, id(json, "channel_id"), false);
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

async fn first_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   match past::ask(query.to_owned(), args).await {
      Ok(found) => found.rows.into_iter().next().unwrap_or_default(),
      Err(err) => {
         app::log(Level::Debug, &format!("reading the cache: {err}"));
         Vec::new()
      },
   }
}

async fn user_name(user: u64) -> String {
   if let Some(name) = STATE.with_borrow(|state| state.names.get(&user).cloned()) {
      return name;
   }
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1",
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
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), json_extract(CAST(v AS TEXT), '$.name') FROM guilds WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}")],
   )
   .await;
   cell_text(row.first()).or_else(|| cell_text(row.get(1)))
}

async fn load_voice_channels() {
   let rows = match past::ask(
      "SELECT k FROM channels WHERE json_extract(CAST(v AS TEXT), '$.type') IN (2, 13)".to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         app::note(&format!("voice channels from the cache: {err}"));
         return;
      },
   };
   let found = rows
      .rows
      .iter()
      .filter_map(|row| {
         cell_text(row.first())?
            .rsplit(':')
            .next()?
            .parse::<u64>()
            .ok()
      })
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

async fn page_node(guild: u64) -> Option<Node> {
   tick();
   let today = clock::day(app::clock());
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
      Some((channel, _)) => {
         channel_name(channel)
            .await
            .unwrap_or_else(|| "A voice channel".to_owned())
      },
      None => "\u{2014}".to_owned(),
   };
   let column = build::column(0, Gap::Medium)?;
   build::add(
      &column,
      build::text(
         "Counts only while your Discord is open, starting from the moment Velacord first saw someone in voice.",
         Lettering::Quiet,
      ),
   );
   let tiles = build::row(0, Gap::Small)?;
   build::add(
      &tiles,
      build::stat(
         "Voice hours 7 days",
         &hours(week_total),
         Some("everyone together"),
         Some(VIOLET),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "People",
         &people.len().to_string(),
         Some("in voice in the last 30 days"),
         Some(BLUE),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Busiest channel",
         &busiest_label,
         busiest
            .map(|(_, seconds)| format!("{} in 7 days", hours(seconds)))
            .as_deref(),
         Some(GREEN),
      ),
   );
   column.put(&tiles, None);
   build::add(&column, build::text("Most time in voice", Lettering::Title));
   if people.is_empty() {
      build::add(
         &column,
         build::text(
            "Nothing counted yet. The leaderboard fills in as people spend time in this server's voice channels.",
            Lettering::Quiet,
         ),
      );
   }
   let board = build::column(0, Gap::Small)?;
   for (rank, (person, week, month)) in people.iter().take(RANK_LIMIT).enumerate() {
      let name = if person.name.is_empty() {
         user_name(person.user).await
      } else {
         person.name.clone()
      };
      let Some(line) = build::row(0, Gap::Small) else {
         continue;
      };
      let place = format!("{}.", rank + 1);
      match rank {
         0 => build::add(&line, build::colored(&place, Lettering::Normal, GOLD)),
         _ => build::add(&line, build::text(&place, Lettering::Quiet)),
      }
      build::add(&line, build::text(&name, Lettering::Normal));
      build::add(
         &line,
         build::text(
            &format!(
               "{} in 7 days \u{b7} {} in 30 days",
               hours(*week),
               hours(*month)
            ),
            Lettering::Quiet,
         ),
      );
      board.put(&line, None);
   }
   column.put(&board, None);
   build::add(&column, build::line());
   build::add(
      &column,
      build::button(
         FORGET,
         "Delete voice stats for this server",
         ButtonLook::Danger,
      ),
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
      screen::toast("Couldn't open the voice leaderboard");
      return;
   };
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let body = build::scroll()?;
      root.put(&body, None);
      body.put(&content, None);
      screen::open_page(&title, &root).ok()
   })();
   match opened {
      Some(mounted) => {
         PAGE.set(Some(Page {
            _mounted: mounted,
            guild,
         }));
      },
      None => screen::toast("Couldn't open the voice leaderboard"),
   }
}

async fn forget_server() {
   let Some(guild) = PAGE.with_borrow(|page| page.as_ref().map(|page| page.guild)) else {
      return;
   };
   let picked = screen::ask(
      Some("Delete voice stats for this server?".to_owned()),
      Some("This deletes the voice time counted for everyone in this server.".to_owned()),
      screen::risky_or_cancel("Delete"),
   )
   .await;
   if picked != Some(0) {
      screen::toast("Nothing was deleted");
      return;
   }
   with_servers(|servers| servers.retain(|server| server.guild != guild));
   save_now();
   PAGE.set(None);
   screen::toast("Voice stats for this server deleted");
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
      format!(
         ", stayed {}{moved_to}",
         clock::span(visit.left.saturating_sub(visit.joined))
      )
   } else if still_here {
      ", still here".to_owned()
   } else {
      String::new()
   };
   (
      visit.joined,
      format!("{} {name} {came}{rest}", clock::time(visit.joined)),
   )
}

async fn open_visitors(channel: u64) {
   tick();
   let at = app::clock();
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
      let root = build::column(DIALOG_ROOT, Gap::Small)?;
      if lines.is_empty() && early.is_empty() {
         build::add(
            &root,
            build::text(
               "Nobody joined or left this channel in the last 24 hours while your Discord was open.",
               Lettering::Quiet,
            ),
         );
      }
      for line in &early {
         build::add(&root, build::text(line, Lettering::Normal));
      }
      for (_, line) in &lines {
         build::add(&root, build::text(line, Lettering::Normal));
      }
      build::add(
         &root,
         build::text(
            "Only the last 24 hours, and only while your Discord was open.",
            Lettering::Quiet,
         ),
      );
      screen::open_dialog(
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
      None => screen::toast("Couldn't show recent voice visitors"),
   }
}

fn menu_row(label: &str, icon: &str, conditional: bool) -> Row {
   Row {
      face:       Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Named(icon.to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: conditional,
      children:   Vec::new(),
   }
}

struct VoiceActivity;

#[velacord_sdk::plugin(
   description: "Counts how long people spend in voice in your servers, with a leaderboard per server and a list of recent visitors per voice channel",
   warning: "Saves who was in voice in your servers and for how long, on this PC",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoiceActivity {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = vec![
         events::listen(HOOK_VOICE, events::Event::VoiceStateUpdate, all).map_err(|_| {
            "This Discord version doesn't share voice updates with plugins".to_owned()
         })?,
      ];
      for (hook, event) in [
         (HOOK_BATCH, events::Event::VoiceStateUpdateBatch.name()),
         (HOOK_PASSIVE, events::Event::PassiveUpdateV2.name()),
         (HOOK_READY, events::Event::Ready.name()),
         (HOOK_SEED, events::Event::ReadySupplemental.name()),
         (HOOK_SEED, events::Event::GuildCreate.name()),
         (HOOK_GUILD_GONE, events::Event::GuildDelete.name()),
         (HOOK_CHANNEL, events::Event::ChannelCreate.name()),
         (HOOK_CHANNEL, events::Event::ChannelUpdate.name()),
         (HOOK_CHANNEL_GONE, events::Event::ChannelDelete.name()),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      let mut menus = Vec::new();
      for (tag, target, row) in [
         (
            MENU_SERVER,
            On::Guild,
            menu_row("Voice leaderboard", "Headphones", false),
         ),
         (
            MENU_CHANNEL,
            On::Channel,
            menu_row("Recent voice visitors", "Headphones", true),
         ),
      ] {
         match menus::add(tag, target, &row) {
            Ok(action) => menus.push(action),
            Err(err) => app::note(&format!("no menu row: {}", err.name())),
         }
      }
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.menus = menus;
      });
      load_voice_channels().await;
      app::later(HOOK_TICK, 0);
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      let json = payload;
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
            for state in json.list("updated_voice_states") {
               handle(&state, guild);
            }
            for user in json
               .list("removed_voice_states")
               .iter()
               .filter_map(|user| user.as_id())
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
            let gone = json.truth("unavailable") != Some(true);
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

   async fn later(tag: u32, _id: u64) {
      match tag {
         HOOK_SAVE => save_later().await,
         HOOK_TICK => {
            loop {
               app::sleep(TICK_MS).await;
               tick();
            }
         },
         _ => {},
      }
   }

   fn row_fits(tag: u32, _target: On, id: u64) -> bool {
      match tag {
         MENU_CHANNEL => STATE.with_borrow(|state| state.voice_channels.contains(&id)),
         MENU_SERVER => true,
         _ => false,
      }
   }

   async fn row_chosen(tag: u32, _child: Option<u32>, _target: On, id: u64) {
      match tag {
         MENU_SERVER => open_leaderboard(id).await,
         MENU_CHANNEL => open_visitors(id).await,
         _ => {},
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (DIALOG_ROOT, Touch::Closed) => DIALOG.set(None),
         (FORGET, Touch::Pressed) => forget_server().await,
         _ => {},
      }
   }
}
