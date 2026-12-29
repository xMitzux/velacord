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
      BTreeMap,
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Spot,
   Tree,
   app,
   data,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   options::{
      self,
      Control,
      OptionRow,
      Switch,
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
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

const SAVED_KEY: &str = "plays";
const COUNT_MINE: &str = "countMine";
const PLAY_LIMIT: usize = 1500;
const MONTH_DAYS: i64 = 30;
const WEEK_DAYS: i64 = 7;
const SHOWN: usize = 10;
const TICK_MS: u32 = 60_000;
const STALE_MS: u64 = 180_000;
const SAVE_DELAY_MS: u32 = 5000;
const FRIEND: i64 = 1;

const HOOK_READY: u32 = 1;
const HOOK_SUPPLEMENTAL: u32 = 2;
const HOOK_PRESENCES: u32 = 3;
const HOOK_PRESENCE: u32 = 4;
const HOOK_SESSIONS: u32 = 5;
const HOOK_FRIEND_ADD: u32 = 6;
const HOOK_FRIEND_REMOVE: u32 = 7;
const HOOK_SAVE: u32 = 8;
const HOOK_TICK: u32 = 9;
const PAGE_ROOT: u32 = 20;
const WIPE: u32 = 21;

const GREEN: u32 = 0x57_F287;
const VIOLET: u32 = 0x7C_5CF6;
const BLUE: u32 = 0x5B_8DEF;
const AMBER: u32 = 0xF0_B232;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct DayTime {
   day: i64,
   ms:  u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Play {
   user: u64,
   game: String,
   days: Vec<DayTime>,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Saved {
   since: u64,
   plays: Vec<Play>,
}

#[derive(Default)]
struct State {
   friends: HashSet<u64>,
   names:   HashMap<u64, String>,
   open:    HashMap<u64, (String, u64)>,
   hooks:   Vec<Listener>,
}

struct Page {
   _mounted: Shown,
   body:     Node,
   content:  Option<Node>,
}

thread_local! {
   static SAVED: RefCell<Option<Saved>> = const { RefCell::new(None) };
   static STATE: RefCell<State> = RefCell::default();
   static MINE: Flag<bool> = const { Flag::new(true) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn define_settings() {
   options::show(&[
      OptionRow {
         key:     COUNT_MINE.to_owned(),
         title:   "Count my own games".to_owned(),
         about:   Some("Also count how long you play, not only your friends".to_owned()),
         control: Control::Switch(Switch {
            on:    true,
            holds: None,
         }),
      },
      OptionRow {
         key:     "open".to_owned(),
         title:   "Open game stats".to_owned(),
         about:   Some("See which games you and your friends play most.".to_owned()),
         control: Control::Button(None),
      },
      OptionRow {
         key:     "wipe".to_owned(),
         title:   "Delete all game stats".to_owned(),
         about:   Some("Start counting from zero. You are asked first.".to_owned()),
         control: Control::Button(None),
      },
   ]);
}

fn load_mine() -> bool {
   match options::read(COUNT_MINE) {
      options::Value::Switch(on) => on,
      _ => true,
   }
}

fn with_saved<R>(work: impl FnOnce(&mut Saved) -> R) -> R {
   SAVED.with_borrow_mut(|saved| {
      let saved = saved.get_or_insert_with(|| store::load::<Saved>(SAVED_KEY).unwrap_or_default());
      if saved.since == 0 {
         saved.since = app::clock();
      }
      work(saved)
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
   refresh_page();
}

fn save_now() {
   let json = with_saved(|saved| {
      let today = clock::day(app::clock());
      for play in &mut saved.plays {
         play.days.retain(|entry| entry.day > today - MONTH_DAYS);
      }
      saved.plays.retain(|play| !play.days.is_empty());
      if saved.plays.len() > PLAY_LIMIT {
         saved
            .plays
            .sort_by_key(|play| std::cmp::Reverse(play.days.iter().map(|entry| entry.day).max()));
         saved.plays.truncate(PLAY_LIMIT);
      }
      saved.to_json()
   });
   if let Err(err) = store::write(SAVED_KEY, &json) {
      app::warn(&format!("saving game stats: {}", err.name()));
      screen::toast("Couldn't save game stats");
   }
}

fn add_time(user: u64, game: &str, ms: u64) {
   if ms == 0 {
      return;
   }
   let today = clock::day(app::clock());
   with_saved(|saved| {
      let index = match saved
         .plays
         .iter()
         .position(|play| play.user == user && play.game == game)
      {
         Some(index) => index,
         None => {
            saved.plays.push(Play {
               user,
               game: game.to_owned(),
               days: Vec::new(),
            });
            saved.plays.len() - 1
         },
      };
      let play = &mut saved.plays[index];
      match play.days.iter_mut().find(|entry| entry.day == today) {
         Some(entry) => entry.ms += ms,
         None => play.days.push(DayTime { day: today, ms }),
      }
   });
   save_soon();
}

fn counted(since: u64, at: u64) -> u64 {
   let elapsed = at.saturating_sub(since);
   if elapsed > STALE_MS { 0 } else { elapsed }
}

fn set_game(user: u64, game: Option<String>) {
   let at = app::clock();
   let closed = STATE.with_borrow_mut(|state| {
      if state.open.get(&user).map(|(open, _)| open) == game.as_ref() {
         return None;
      }
      let closed = state.open.remove(&user);
      if let Some(game) = game {
         state.open.insert(user, (game, at));
      }
      closed
   });
   if let Some((game, since)) = closed {
      add_time(user, &game, counted(since, at));
   }
}

fn tick() {
   let at = app::clock();
   let finished = STATE.with_borrow_mut(|state| {
      state
         .open
         .iter_mut()
         .map(|(user, (game, since))| {
            let ms = counted(*since, at);
            *since = at;
            (*user, game.clone(), ms)
         })
         .collect::<Vec<_>>()
   });
   for (user, game, ms) in finished {
      add_time(user, &game, ms);
   }
}

fn stop_all() {
   tick();
   STATE.with_borrow_mut(|state| state.open.clear());
}

fn game_in(activities: Option<Tree>) -> Option<String> {
   activities?
      .items()
      .iter()
      .filter(|activity| activity.whole("type") == Some(0))
      .find_map(|activity| {
         activity
            .text("name")
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
      })
}

fn user_of(presence: &Tree) -> Option<u64> {
   presence.id("user_id").or_else(|| presence.id("user/id"))
}

fn name_in(user: &Tree) -> Option<String> {
   ["global_name", "username"].into_iter().find_map(|key| {
      user
         .field(key)
         .and_then(|name| name.as_text())
         .filter(|name| !name.is_empty())
   })
}

fn read_presence(presence: &Tree) {
   let Some(user) = user_of(presence) else {
      return;
   };
   if Some(user) == app::me() {
      return;
   }
   let friend = STATE.with_borrow(|state| state.friends.contains(&user));
   if !friend {
      return;
   }
   if let Some(name) = presence.at("user").as_ref().and_then(name_in) {
      STATE.with_borrow_mut(|state| state.names.insert(user, name));
   }
   let offline = presence
      .text("status")
      .is_some_and(|status| status == "offline" || status == "invisible");
   let game = if offline {
      None
   } else {
      game_in(presence.at("activities"))
   };
   set_game(user, game);
}

fn read_presences(json: &Tree) {
   if json.sort() == data::Kind::List {
      for presence in json.items() {
         read_presence(&presence);
      }
      return;
   }
   let Some(merged) = json.at("merged_presences") else {
      return;
   };
   if let Some(friends) = merged.at("friends") {
      for presence in friends.items() {
         read_presence(&presence);
      }
   }
}

fn read_sessions(sessions: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   if !MINE.get() {
      return;
   }
   let list = sessions.items();
   let chosen = list
      .iter()
      .find(|session| session.text("session_id").as_deref() == Some("all"))
      .or_else(|| list.first());
   let game = chosen.and_then(|session| {
      let status = session.text("status");
      if status.as_deref() == Some("offline") {
         None
      } else {
         game_in(session.at("activities"))
      }
   });
   set_game(me, game);
}

fn read_friends(list: &Tree) {
   let mut friends = HashSet::new();
   let mut names = Vec::new();
   for relation in list.items() {
      if relation.whole("type") != Some(FRIEND) {
         continue;
      }
      let user = relation.at("user");
      let Some(id) = relation
         .id("id")
         .or_else(|| relation.id("user_id"))
         .or_else(|| {
            user
               .as_ref()
               .and_then(|user| user.at("id"))
               .and_then(|id| id.as_id())
         })
      else {
         continue;
      };
      friends.insert(id);
      if let Some(name) = user.as_ref().and_then(name_in) {
         names.push((id, name));
      }
   }
   STATE.with_borrow_mut(|state| {
      state.friends = friends;
      state.names.extend(names);
   });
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

async fn load_friends() {
   let rows = match past::ask(
      "SELECT r.k, json_extract(CAST(r.v AS TEXT), '$.type'), \
       json_extract(CAST(u.v AS TEXT), '$.global_name'), json_extract(CAST(u.v AS TEXT), '$.username') \
       FROM relationships r LEFT JOIN users u ON u.k = r.k"
         .to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         app::note(&format!("reading friends: {err}"));
         return;
      },
   };
   let mut friends = Vec::new();
   for row in &rows.rows {
      if cell_text(row.get(1)).and_then(|kind| kind.parse::<i64>().ok()) != Some(FRIEND) {
         continue;
      }
      let Some(id) = cell_text(row.first()).and_then(|key| key.parse::<u64>().ok()) else {
         continue;
      };
      friends.push((id, cell_text(row.get(2)).or_else(|| cell_text(row.get(3)))));
   }
   STATE.with_borrow_mut(|state| {
      for (id, name) in friends {
         state.friends.insert(id);
         if let Some(name) = name {
            state.names.entry(id).or_insert(name);
         }
      }
   });
}

async fn learn_names(users: Vec<u64>) {
   let missing = STATE.with_borrow(|state| {
      users
         .into_iter()
         .filter(|user| !state.names.contains_key(user))
         .collect::<Vec<_>>()
   });
   if missing.is_empty() {
      return;
   }
   let marks = vec!["?"; missing.len()].join(",");
   let query = format!(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k IN ({marks})"
   );
   let Ok(rows) = past::ask(
      query,
      missing.iter().map(|id| format!("{id:020}")).collect(),
   )
   .await
   else {
      return;
   };
   let found = rows
      .rows
      .iter()
      .filter_map(|row| {
         let id = cell_text(row.first())?.parse::<u64>().ok()?;
         Some((id, cell_text(row.get(1)).or_else(|| cell_text(row.get(2)))?))
      })
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.names.extend(found));
}

fn name_of(user: u64) -> String {
   STATE
      .with_borrow(|state| state.names.get(&user).cloned())
      .unwrap_or_else(|| "Someone".to_owned())
}

fn within(play: &Play, days: i64) -> u64 {
   let today = clock::day(app::clock());
   play
      .days
      .iter()
      .filter(|entry| entry.day > today - days)
      .map(|entry| entry.ms)
      .sum()
}

fn span_or_dash(ms: u64) -> String {
   if ms == 0 {
      "\u{2014}".to_owned()
   } else {
      clock::span(ms)
   }
}

struct GameRow {
   game:    String,
   total:   u64,
   players: Vec<(u64, u64)>,
}

fn friend_games(plays: &[Play], me: Option<u64>) -> Vec<GameRow> {
   let mut games: BTreeMap<String, GameRow> = BTreeMap::new();
   for play in plays.iter().filter(|play| Some(play.user) != me) {
      let ms = within(play, MONTH_DAYS);
      if ms == 0 {
         continue;
      }
      let row = games.entry(play.game.clone()).or_insert_with(|| {
         GameRow {
            game:    play.game.clone(),
            total:   0,
            players: Vec::new(),
         }
      });
      row.total += ms;
      row.players.push((play.user, ms));
   }
   let mut rows = games.into_values().collect::<Vec<_>>();
   for row in &mut rows {
      row.players.sort_by_key(|(_, ms)| std::cmp::Reverse(*ms));
   }
   rows.sort_by_key(|row| std::cmp::Reverse(row.total));
   rows
}

fn people(count: usize) -> String {
   if count == 1 {
      "1 friend".to_owned()
   } else {
      format!("{count} friends")
   }
}

fn content_node() -> Option<Node> {
   let saved = with_saved(|saved| saved.clone());
   let me = app::me();
   let column = build::column(0, Gap::Medium)?;
   let friends = friend_games(&saved.plays, me);
   let mut mine = saved
      .plays
      .iter()
      .filter(|play| Some(play.user) == me && within(play, MONTH_DAYS) > 0)
      .cloned()
      .collect::<Vec<_>>();
   mine.sort_by_key(|play| std::cmp::Reverse(within(play, MONTH_DAYS)));
   let games_seen = saved
      .plays
      .iter()
      .filter(|play| within(play, MONTH_DAYS) > 0)
      .map(|play| play.game.as_str())
      .collect::<HashSet<_>>()
      .len();
   let week = mine.iter().map(|play| within(play, WEEK_DAYS)).sum::<u64>();
   let tiles = build::row(0, Gap::Small)?;
   build::add(
      &tiles,
      build::stat(
         "Games seen",
         &games_seen.to_string(),
         Some("by you and your friends, last 30 days"),
         Some(VIOLET),
      ),
   );
   let top_friend_game = friends.first();
   build::add(
      &tiles,
      build::stat(
         "Most played by friends",
         &top_friend_game.map_or_else(|| "\u{2014}".to_owned(), |row| row.game.clone()),
         Some(&top_friend_game.map_or_else(
            || "nothing seen yet".to_owned(),
            |row| {
               format!(
                  "{} by {}",
                  clock::span(row.total),
                  people(row.players.len())
               )
            },
         )),
         Some(GREEN),
      ),
   );
   let top_mine = mine.first();
   build::add(
      &tiles,
      build::stat(
         "Your top game",
         &top_mine.map_or_else(|| "\u{2014}".to_owned(), |play| play.game.clone()),
         Some(&top_mine.map_or_else(
            || "nothing seen yet".to_owned(),
            |play| format!("{} in 30 days", clock::span(within(play, MONTH_DAYS))),
         )),
         Some(BLUE),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Your play time 7 days",
         &span_or_dash(week),
         Some(if MINE.get() {
            "all games together"
         } else {
            "counting your games is off"
         }),
         Some(AMBER),
      ),
   );
   column.put(&tiles, None);
   build::add(
      &column,
      build::text(
         &format!(
            "Only counts while your Discord is open, so real play times are higher. Counting since {}, \
             keeps the last 30 days.",
            clock::date(saved.since)
         ),
         Lettering::Quiet,
      ),
   );
   let card = build::card(Some("Top games among your friends"), Some(GREEN))?;
   if friends.is_empty() {
      build::add(
         &card,
         build::text(
            "Nothing seen yet. Games show up here while your friends play them.",
            Lettering::Quiet,
         ),
      );
   }
   for row in friends.iter().take(SHOWN) {
      let words = build::column(0, Gap::Tiny)?;
      build::add(&words, build::text(&row.game, Lettering::Label));
      let who = row
         .players
         .iter()
         .take(4)
         .map(|(user, ms)| format!("{} {}", name_of(*user), clock::span(*ms)))
         .collect::<Vec<_>>()
         .join(", ");
      let more = row.players.len().saturating_sub(4);
      let who = if more > 0 {
         format!("{who} and {more} more")
      } else {
         who
      };
      build::add(
         &words,
         build::text(
            &format!(
               "{} in 30 days by {} \u{b7} {who}",
               clock::span(row.total),
               people(row.players.len())
            ),
            Lettering::Quiet,
         ),
      );
      card.put(&words, None);
   }
   column.put(&card, None);
   let card = build::card(Some("Your games"), Some(BLUE))?;
   if mine.is_empty() {
      build::add(
         &card,
         build::text(
            if MINE.get() {
               "Nothing seen yet. Your games show up here while you play with Discord open."
            } else {
               "Turn on Count my own games in the plugin settings to fill this in."
            },
            Lettering::Quiet,
         ),
      );
   }
   for play in mine.iter().take(SHOWN) {
      let words = build::column(0, Gap::Tiny)?;
      build::add(&words, build::text(&play.game, Lettering::Label));
      build::add(
         &words,
         build::text(
            &format!(
               "{} in 7 days \u{b7} {} in 30 days",
               span_or_dash(within(play, WEEK_DAYS)),
               clock::span(within(play, MONTH_DAYS))
            ),
            Lettering::Quiet,
         ),
      );
      card.put(&words, None);
   }
   column.put(&card, None);
   build::add(&column, build::line());
   build::add(
      &column,
      build::button(WIPE, "Delete all game stats", ButtonLook::Danger),
   );
   Some(column)
}

fn refresh_page() {
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      let Some(fresh) = content_node() else {
         return;
      };
      if let Some(old) = page.content.take() {
         page.body.take(&old);
      }
      page.body.put(&fresh, None);
      page.content = Some(fresh);
   });
}

async fn open_stats() {
   tick();
   let users = with_saved(|saved| {
      saved
         .plays
         .iter()
         .map(|play| play.user)
         .collect::<HashSet<_>>()
   });
   learn_names(users.into_iter().collect()).await;
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let body = build::scroll()?;
      root.put(&body, None);
      let mounted = screen::open_page("Game stats", &root).ok()?;
      Some(Page {
         _mounted: mounted,
         body,
         content: None,
      })
   })();
   match opened {
      Some(page) => {
         PAGE.set(Some(page));
         refresh_page();
      },
      None => screen::toast("Couldn't open game stats"),
   }
}

async fn wipe_all() {
   let picked = screen::ask(
      Some("Delete all game stats?".to_owned()),
      Some("This deletes every play time counted for you and your friends.".to_owned()),
      screen::risky_or_cancel("Delete"),
   )
   .await;
   if picked != Some(0) {
      screen::toast("Nothing was deleted");
      return;
   }
   let at = app::clock();
   STATE.with_borrow_mut(|state| {
      for (_, since) in state.open.values_mut() {
         *since = at;
      }
   });
   SAVED.set(Some(Saved {
      since: at,
      plays: Vec::new(),
   }));
   save_now();
   refresh_page();
   screen::toast("All game stats deleted");
}

struct GameStats;

#[velacord_sdk::plugin(
   description: "Shows which games you and your friends play most, counted while Discord is open",
   warning: "Saves which games you and your friends play and for how long on this PC, for 30 days",
   version: "1.0.3",
   author: "Velacord",
)]
impl Plugin for GameStats {
   async fn start() -> Result<(), String> {
      define_settings();
      MINE.set(load_mine());
      let all = Only::ALL;
      let presence = events::listen(HOOK_PRESENCE, "PRESENCE_UPDATE", all)
         .map_err(|_| "This Discord version doesn't share what friends are playing".to_owned())?;
      let mut hooks = vec![presence];
      for (hook, event) in [
         (HOOK_READY, events::Event::Ready.name()),
         (HOOK_SUPPLEMENTAL, events::Event::ReadySupplemental.name()),
         (HOOK_PRESENCES, "PRESENCES_REPLACE"),
         (HOOK_SESSIONS, "SESSIONS_REPLACE"),
         (HOOK_FRIEND_ADD, events::Event::RelationshipAdd.name()),
         (HOOK_FRIEND_REMOVE, events::Event::RelationshipRemove.name()),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      load_friends().await;
      app::later(HOOK_TICK, 0);
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      let json = payload;
      match tag {
         HOOK_READY => {
            stop_all();
            if let Some(list) = json.at("relationships") {
               read_friends(&list);
            }
            if let Some(sessions) = json.at("sessions") {
               read_sessions(&sessions);
            }
         },
         HOOK_SUPPLEMENTAL | HOOK_PRESENCES => read_presences(&json),
         HOOK_PRESENCE => read_presence(&json),
         HOOK_SESSIONS => {
            if json.sort() == data::Kind::List {
               read_sessions(&json);
            }
         },
         HOOK_FRIEND_ADD => {
            if json.whole("type") == Some(FRIEND)
               && let Some(id) = json.id("id")
            {
               let name = json.at("user").as_ref().and_then(name_in);
               STATE.with_borrow_mut(|state| {
                  state.friends.insert(id);
                  if let Some(name) = name {
                     state.names.insert(id, name);
                  }
               });
            }
         },
         HOOK_FRIEND_REMOVE => {
            if let Some(id) = json.id("id") {
               STATE.with_borrow_mut(|state| state.friends.remove(&id));
               set_game(id, None);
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

   async fn changed(key: String, _value: options::Value) {
      if key == COUNT_MINE {
         let on = load_mine();
         MINE.set(on);
         if !on && let Some(me) = app::me() {
            set_game(me, None);
         }
         screen::toast(if on {
            "Your own games count again from your next game"
         } else {
            "Your own games are no longer counted"
         });
      }
   }

   async fn pressed(key: String) {
      match key.as_str() {
         "open" => open_stats().await,
         "wipe" => wipe_all().await,
         _ => {},
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (WIPE, Touch::Pressed) => wipe_all().await,
         _ => {},
      }
   }
}
