use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   Hold,
   Tree,
   app,
   clock,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   names,
   past,
   rest,
   screen,
   screen::{
      Note,
      PictureShape,
   },
   store,
};

const JOIN_MESSAGE: u64 = 7;
const FRIEND: u64 = 1;
const HOUR_MS: u64 = 3_600_000;
const JOIN_LIMIT: usize = 5_000;
const WARNED_KEY: &str = "warned";
const WARNED_LIMIT: usize = 500;
const FRIENDS_TAG: u32 = 1;
const MESSAGES_TAG: u32 = 2;

impl Window {
   const fn ms(self) -> u64 {
      HOUR_MS
         * match self {
            Self::Hour => 1,
            Self::Six => 6,
            Self::Day => 24,
            Self::ThreeDays => 72,
         }
   }
}

velacord_sdk::options! {
   window = one_of Window {
      Hour as "1" "1 hour",
      Six as "6" "6 hours",
      *Day as "24" "1 day",
      ThreeDays as "72" "3 days",
   },
      "Joined within",
      "Warn when the person joined a shared server this recently";
}

#[derive(Default)]
struct State {
   window:  Option<u64>,
   joins:   HashMap<u64, (u64, u64)>,
   friends: HashSet<u64>,
   warned:  Vec<u64>,
   loaded:  bool,
}

velacord_sdk::memory! {
   STATE: State;
}

fn window_ms() -> u64 {
   STATE.with_borrow_mut(|state| {
      *state
         .window
         .get_or_insert_with(|| Options::load().window.ms())
   })
}

async fn load_friends() {
   if let Some(friends) = names::friends().await {
      STATE.with_borrow_mut(|state| {
         state.friends = friends;
         state.loaded = true;
      });
   }
}

fn load_warned() -> Vec<u64> {
   store::load::<Tree>(WARNED_KEY)
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| item.as_id())
            .collect()
      })
      .unwrap_or_default()
}

fn save_warned(warned: &[u64]) {
   let list = warned
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = store::write(WARNED_KEY, &format!("[{list}]")) {
      app::warn(&format!("join-then-dm-alert: saving: {err:?}"));
   }
}

fn remember_join(user: u64, guild: u64, at: u64) {
   STATE.with_borrow_mut(|state| {
      if state.joins.len() >= JOIN_LIMIT {
         let cutoff = app::clock().saturating_sub(HOUR_MS * 72);
         state.joins.retain(|_, (_, joined)| *joined >= cutoff);
         if state.joins.len() >= JOIN_LIMIT {
            state.joins.clear();
         }
      }
      state.joins.insert(user, (guild, at));
   });
}

async fn cached_join(user: u64, since: u64) -> Option<(u64, u64)> {
   let rows = past::ask(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.joined_at') FROM members WHERE k LIKE ?"
         .to_owned(),
      vec![format!("%:{user:020}")],
   )
   .await
   .ok()?;
   rows
      .rows
      .iter()
      .filter_map(|row| {
         let guild = row.text(0)?.split(':').next()?.parse::<u64>().ok()?;
         let joined = clock::read(&row.text(1)?)?;
         Some((guild, joined))
      })
      .filter(|(_, joined)| *joined >= since)
      .max_by_key(|(_, joined)| *joined)
}

async fn earlier_message(channel: u64, message: u64) -> bool {
   match rest::get(format!(
      "/channels/{channel}/messages?limit=1&before={message}"
   ))
   .await
   {
      Ok(response) if (200..300).contains(&response.status) => {
         response
            .body
            .tree()
            .is_some_and(|list| !list.items().is_empty())
      },
      Ok(response) => {
         app::note(&format!(
            "join-then-dm-alert: history answered {}",
            response.status
         ));
         false
      },
      Err(err) => {
         app::note(&format!("join-then-dm-alert: history: {err:?}"));
         false
      },
   }
}

async fn talked_before(channel: u64, message: u64, me: u64) -> bool {
   let rows = past::ask(
      "SELECT 1 FROM messages WHERE k > ? AND k < ? \
       AND CAST(json_extract(CAST(v AS TEXT), '$.author.id') AS TEXT) = ? LIMIT 1"
         .to_owned(),
      vec![
         format!("{channel:020}:"),
         format!("{channel:020}:{message:020}"),
         me.to_string(),
      ],
   )
   .await;
   rows.is_ok_and(|rows| !rows.rows.is_empty())
}

fn ago(ms: u64) -> String {
   let minutes = ms / 60_000;
   match minutes {
      0 => "just now".to_owned(),
      1 => "1 minute ago".to_owned(),
      2..=59 => format!("{minutes} minutes ago"),
      60..=119 => "1 hour ago".to_owned(),
      _ if minutes < 48 * 60 => format!("{} hours ago", minutes / 60),
      _ => format!("{} days ago", minutes / 1440),
   }
}

async fn on_direct(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   let Some(author) = json.at("author") else {
      return;
   };
   let (Some(user), Some(channel), Some(message)) =
      (author.id("id"), json.channel(), json.id("id"))
   else {
      return;
   };
   if user == me || author.truth("bot").unwrap_or(false) {
      return;
   }
   let skip = STATE.with_borrow(|state| {
      !state.loaded || state.friends.contains(&user) || state.warned.contains(&user)
   });
   if skip {
      return;
   }
   let at = app::clock();
   let since = at.saturating_sub(window_ms());
   let seen = STATE.with_borrow(|state| {
      state
         .joins
         .get(&user)
         .copied()
         .filter(|(_, joined)| *joined >= since)
   });
   let join = match seen {
      Some(join) => Some(join),
      None => cached_join(user, since).await,
   };
   let Some((guild, joined)) = join else {
      return;
   };
   if talked_before(channel, message, me).await || earlier_message(channel, message).await {
      return;
   }
   let warned = STATE.with_borrow_mut(|state| {
      if state.warned.contains(&user) {
         return None;
      }
      state.warned.push(user);
      if state.warned.len() > WARNED_LIMIT {
         state.warned.remove(0);
      }
      Some(state.warned.clone())
   });
   let Some(warned) = warned else {
      return;
   };
   save_warned(&warned);
   let name = author
      .word("global_name")
      .or_else(|| author.word("username"))
      .unwrap_or_else(|| "Someone".to_owned());
   let server = names::server(guild)
      .await
      .unwrap_or_else(|| "a server you share".to_owned());
   let title = format!("First message from {name}");
   let body = format!(
      "{name} just wrote to you for the first time and joined {server} {}. People who join a server only to message its members are often scammers. Be careful with links, files, downloads and offers.",
      ago(at.saturating_sub(joined))
   );
   match author.word("avatar") {
      Some(hash) => {
         screen::notify(&Note::new(&title, &body).with(
            &format!("https://cdn.discordapp.com/avatars/{user}/{hash}.png?size=128"),
            PictureShape::Circle,
         ))
      },
      None => screen::notify(&Note::new(&title, &body)),
   }
}

async fn on_message(json: &Tree) {
   let kind = json.id("type").unwrap_or(0);
   if let Some(guild) = json.guild() {
      if kind == JOIN_MESSAGE
         && let Some(user) = json
            .at("author")
            .and_then(|author| author.at("id"))
            .and_then(|value| value.id(""))
      {
         remember_join(user, guild, app::clock());
      }
      return;
   }
   if kind == 0 || kind == 19 {
      on_direct(json).await;
   }
}

fn on_relationship(json: &Tree, event: &str) {
   let Some(user) = json.id("id") else {
      return;
   };
   let friend = event == "RELATIONSHIP_ADD" && json.id("type") == Some(FRIEND);
   STATE.with_borrow_mut(|state| {
      if friend {
         state.friends.insert(user);
      } else if event == "RELATIONSHIP_REMOVE" {
         state.friends.remove(&user);
      }
   });
}

struct JoinThenDmAlert;

#[velacord_sdk::plugin(
   options: Options,
   description: "Warns you when a stranger messages you right after joining a server you share, a typical scam pattern",
   warning: "Before it warns you, it asks Discord whether that chat already had an earlier message, so old chats stay quiet. Keeps the IDs of people it already warned you about on your PC, so it warns only once",
   version: "1.0.4",
   author: "Velacord",
)]
impl Plugin for JoinThenDmAlert {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen(MESSAGES_TAG, Event::MessageCreate, all).hold()?;
      events::watch([
         (FRIENDS_TAG, "RELATIONSHIP_ADD"),
         (FRIENDS_TAG, "RELATIONSHIP_REMOVE"),
      ]);
      let warned = load_warned();
      STATE.with_borrow_mut(|state| {
         state.warned = warned;
      });
      load_friends().await;
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      let json = payload;
      if tag == FRIENDS_TAG {
         on_relationship(&json, &payload.name);
      } else {
         on_message(&json).await;
      }
   }

   async fn account(_user: u64) {
      STATE.with_borrow_mut(|state| {
         state.joins.clear();
         state.loaded = false;
      });
      load_friends().await;
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.window = Some(options.window.ms()));
   }
}
