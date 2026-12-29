use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   past::{
      self,
      Cell,
      Table,
   },
   rest,
   screen,
};

const FRIEND: u64 = 1;
const DIRECT_MESSAGE: u64 = 1;
const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
const DAY_MS: u64 = 86_400_000;
const NEW_ACCOUNT_DAYS: u64 = 30;
const YOUNG_ACCOUNT_DAYS: u64 = 180;
const WATCH_MS: u32 = 500;
const INFO_LIMIT: usize = 500;
const PEER_LIMIT: usize = 2_000;
const MAX_RETRY_MS: f64 = 60_000.0;
const NEW_COLOR: u32 = 0xFFF0_B232;
const PLAIN_COLOR: u32 = 0xFF94_9BA4;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "onlyStandsOut",
      title = "Only when something stands out",
      about = "Hide the line for older accounts you share servers and friends with",
      usual = true
   )]
   only_stands_out: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Author,
   Watch,
   Fetch,
   Friends,
   RelationshipAdd,
   RelationshipUpdate,
   RelationshipRemove,
}

#[derive(Clone, Copy)]
struct Info {
   hidden:         bool,
   mutual_servers: Option<usize>,
   mutual_friends: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Spot {
   guild:   Option<u64>,
   channel: Option<u64>,
}

#[derive(Default)]
struct State {
   me:        Option<u64>,
   spot:      Option<Spot>,
   clock:     u64,
   friends:   HashSet<u64>,
   peers:     HashMap<u64, Option<u64>>,
   info:      HashMap<u64, Info>,
   queued:    HashSet<u64>,
   pending:   Vec<u64>,
   watching:  bool,
   decorator: Option<Marker>,
   hooks:     Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static ONLY_STANDS_OUT: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

fn stands_out(user: u64, clock: u64, info: Info) -> bool {
   let created = (user >> 22) + DISCORD_EPOCH_MS;
   let days = clock.saturating_sub(created) / DAY_MS;
   days < YOUNG_ACCOUNT_DAYS || info.mutual_servers == Some(0) || info.mutual_friends == Some(0)
}

fn snowflake(value: &Tree) -> Option<u64> {
   match value.sort() {
      Kind::Text => value.as_text()?.trim().parse().ok(),
      _ => value.as_id(),
   }
   .filter(|id| *id != 0)
}

fn cell_text(rows: &Table, row: usize, column: usize) -> Option<String> {
   match rows.rows.get(row)?.get(column)? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Whole(number) => Some(number.to_string()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Number(_) | Cell::Nothing => None,
   }
}

fn key_id(key: &str) -> Option<u64> {
   key.rsplit(':')
      .next()?
      .trim()
      .parse()
      .ok()
      .filter(|id| *id != 0)
}

fn invalidate(user: Option<u64>) {
   STATE.with_borrow(|state| {
      if let Some(decorator) = &state.decorator {
         decorator.refresh(user);
      }
   });
}

fn plural(amount: u64, one: &str, many: &str) -> String {
   if amount == 1 {
      format!("1 {one}")
   } else {
      format!("{amount} {many}")
   }
}

fn age(days: u64) -> String {
   match days {
      0 => "account less than a day old".to_owned(),
      1..60 => format!("account {} old", plural(days, "day", "days")),
      60..730 => format!("account {} old", plural(days / 30, "month", "months")),
      _ => format!("account {} old", plural(days / 365, "year", "years")),
   }
}

fn line(user: u64, clock: u64, info: Info) -> Drawing {
   let created = (user >> 22) + DISCORD_EPOCH_MS;
   let days = clock.saturating_sub(created) / DAY_MS;
   let all = !ONLY_STANDS_OUT.get();
   let mut parts = vec!["Not a friend".to_owned()];
   if all || days < YOUNG_ACCOUNT_DAYS {
      parts.push(age(days));
   }
   if let Some(servers) = info.mutual_servers
      && (all || servers == 0)
   {
      parts.push(match servers {
         0 => "no shared servers".to_owned(),
         _ => {
            plural(
               u64::try_from(servers).unwrap_or(u64::MAX),
               "shared server",
               "shared servers",
            )
         },
      });
   }
   if let Some(friends) = info.mutual_friends
      && (all || friends == 0)
   {
      parts.push(match friends {
         0 => "no shared friends".to_owned(),
         _ => plural(friends, "shared friend", "shared friends"),
      });
   }
   Drawing {
      pieces: vec![Piece {
         text:    parts.join(" · "),
         color:   Some(if days < NEW_ACCOUNT_DAYS {
            NEW_COLOR
         } else {
            PLAIN_COLOR
         }),
         symbols: Vec::new(),
      }],
      wash:   None,
   }
}

async fn load_friends() {
   let rows = match past::ask(
      "SELECT json_extract(CAST(v AS TEXT), '$.user_id'), k FROM relationships \
       WHERE json_extract(CAST(v AS TEXT), '$.type') = CAST(? AS INTEGER)"
         .to_owned(),
      vec![FRIEND.to_string()],
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         app::warn(&format!("could not read friends: {err}"));
         return;
      },
   };
   let friends: HashSet<u64> = (0..rows.rows.len())
      .filter_map(|row| {
         cell_text(&rows, row, 0)
            .and_then(|id| id.parse().ok())
            .or_else(|| cell_text(&rows, row, 1).and_then(|key| key_id(&key)))
      })
      .collect();
   app::note(&format!("{} friends known", friends.len()));
   STATE.with_borrow_mut(|state| state.friends = friends);
   invalidate(None);
}

async fn learn_peer(channel: u64, me: Option<u64>) {
   let rows = past::ask(
      "SELECT json_extract(CAST(v AS TEXT), '$.type'), json_extract(CAST(v AS TEXT), '$.recipient_ids') \
       FROM channels WHERE k LIKE ? LIMIT 1"
         .to_owned(),
      vec![format!("%{channel:020}")],
   )
   .await;
   let peer = rows.ok().and_then(|rows| {
      let kind = cell_text(&rows, 0, 0)?.parse::<u64>().ok()?;
      if kind != DIRECT_MESSAGE {
         return None;
      }
      let recipients = Tree::parse(&cell_text(&rows, 0, 1)?)?;
      recipients
         .items()
         .iter()
         .filter_map(snowflake)
         .find(|id| Some(*id) != me)
   });
   STATE.with_borrow_mut(|state| {
      if state.peers.len() >= PEER_LIMIT {
         state.peers.clear();
      }
      state.peers.insert(channel, peer);
   });
   if let Some(peer) = peer {
      invalidate(Some(peer));
   }
}

async fn watch() {
   if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.watching, true)) {
      return;
   }
   loop {
      let place = screen::here();
      let spot = Spot {
         guild:   place.guild,
         channel: place.channel,
      };
      let clock = app::clock();
      let (moved, unknown, me) = STATE.with_borrow_mut(|state| {
         state.clock = clock;
         let moved = state.spot != Some(spot);
         state.spot = Some(spot);
         let unknown = match (spot.guild, spot.channel) {
            (None, Some(channel)) if !state.peers.contains_key(&channel) => Some(channel),
            _ => None,
         };
         (moved, unknown, state.me)
      });
      if let Some(channel) = unknown {
         learn_peer(channel, me).await;
      }
      if moved {
         invalidate(None);
      }
      screen::moved(WATCH_MS).await;
   }
}

async fn fetch(user: u64) -> Info {
   let path =
      format!("/users/{user}/profile?with_mutual_guilds=true&with_mutual_friends_count=true");
   let failed = Info {
      hidden:         false,
      mutual_servers: None,
      mutual_friends: None,
   };
   for _ in 0..2 {
      let response = match rest::get(path.clone()).await {
         Ok(response) => response,
         Err(err) => {
            app::warn(&format!("profile of {user}: {}", err.name()));
            return failed;
         },
      };
      let body = response.body.tree();
      if response.status == 429 {
         let wait = body
            .as_ref()
            .and_then(|body| body.number("retry_after"))
            .unwrap_or(5.0);
         let wait_ms = (wait * 1000.0).clamp(1000.0, MAX_RETRY_MS);
         app::note(&format!("profiles are rate limited for {wait_ms} ms"));
         #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped above"
         )]
         let pause = wait_ms as u32;
         app::sleep(pause).await;
         continue;
      }
      if !(200..300).contains(&response.status) {
         app::warn(&format!("profile of {user}: HTTP {}", response.status));
         return failed;
      }
      let Some(body) = body else {
         return failed;
      };
      let flag = |key: &str| {
         body
            .at("user")
            .and_then(|account| account.field(key)?.as_truth())
            .unwrap_or(false)
      };
      return Info {
         hidden:         flag("bot") || flag("system"),
         mutual_servers: body.at("mutual_guilds").map(|list| list.items().len()),
         mutual_friends: body.id("mutual_friends_count"),
      };
   }
   failed
}

async fn fetch_pending() {
   loop {
      let next = STATE.with_borrow_mut(|state| state.pending.pop());
      let Some(user) = next else {
         return;
      };
      let info = fetch(user).await;
      STATE.with_borrow_mut(|state| {
         if state.info.len() >= INFO_LIMIT {
            state.info.clear();
         }
         state.info.insert(user, info);
         state.queued.remove(&user);
      });
      invalidate(Some(user));
   }
}

struct StrangerInfo;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "In direct messages with someone who is not your friend, shows how old their account is and what you have in common",
   warning: "Asks Discord for the profile of people who are not your friends, to count servers and friends you share. Nothing is saved",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerInfo {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::RelationshipAdd, Event::RelationshipAdd),
         (Hook::RelationshipUpdate, Event::RelationshipUpdate),
         (Hook::RelationshipRemove, Event::RelationshipRemove),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("{} is not tracked: {}", event.name(), err.name())),
         }
      }
      let decorator = marks::add(Hook::Author, Place::AuthorName, 0).map_err(|err| err.name())?;
      ONLY_STANDS_OUT.set(Options::load().only_stands_out);
      STATE.with_borrow_mut(|state| {
         state.me = app::me();
         state.clock = app::clock();
         state.hooks = hooks;
         state.decorator = Some(decorator);
      });
      app::later(Hook::Friends, 0);
      app::later(Hook::Watch, 0);
      Ok(())
   }

   fn draw(tag: Hook, id: u64) -> Option<Drawing> {
      if tag != Hook::Author {
         return None;
      }
      STATE.with_borrow_mut(|state| {
         let spot = state.spot?;
         if spot.guild.is_some() || state.me == Some(id) || state.friends.contains(&id) {
            return None;
         }
         if state.peers.get(&spot.channel?).copied().flatten() != Some(id) {
            return None;
         }
         match state.info.get(&id) {
            Some(info) if info.hidden => None,
            Some(info) if ONLY_STANDS_OUT.get() && !stands_out(id, state.clock, *info) => None,
            Some(info) => Some(line(id, state.clock, *info)),
            None => {
               if state.queued.insert(id) {
                  state.pending.push(id);
                  app::later(Hook::Fetch, id);
               }
               None
            },
         }
      })
   }

   async fn later(tag: Hook, _id: u64) {
      match tag {
         Hook::Watch => watch().await,
         Hook::Fetch => fetch_pending().await,
         Hook::Friends => load_friends().await,
         _ => {},
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      ONLY_STANDS_OUT.set(options.only_stands_out);
      invalidate(None);
      screen::toast("Saved");
   }

   async fn heard(tag: Hook, _payload: &Heard) {
      if matches!(
         tag,
         Hook::RelationshipAdd | Hook::RelationshipUpdate | Hook::RelationshipRemove
      ) {
         load_friends().await;
      }
   }
}
