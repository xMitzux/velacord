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
   Tree,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   past::{
      self,
      Cell,
   },
   screen::{
      self,
      Note,
      PictureShape,
   },
};

const REACTION_ADD: &str = "MESSAGE_REACTION_ADD";
const GROUP_MS: u32 = 10_000;
const SNIPPET_CHARS: usize = 80;
const PENDING_LIMIT: usize = 50;
const STATUS_FIELD: u64 = 11;
const FRIEND: i64 = 1;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Where {
   #[offer(value = "everywhere", label = "Everywhere")]
   Everywhere,
   #[offer(value = "dms", label = "Only DMs")]
   OnlyDms,
   #[offer(value = "dmsFriends", label = "DMs and friends")]
   DmsAndFriends,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "where",
      title = "Where",
      about = "Which reactions on your messages you get a notification for. DMs and friends also covers reactions from friends in servers",
      usual = Where::OnlyDms
   )]
   place:   Where,
   #[option(
      key = "users",
      title = "People to ignore",
      about = "You never get a notification when these people react",
      usual = "",
      ids = "people"
   )]
   ignored: String,
}

#[derive(Clone)]
struct Settings {
   place:   Where,
   ignored: HashSet<u64>,
}

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Reaction,
   Ready,
   Proto,
   RelationAdd,
   RelationRemove,
   Flush,
}

#[derive(Clone)]
struct Reaction {
   user:    u64,
   message: u64,
   channel: u64,
   emoji:   String,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Listener>,
   friends: HashSet<u64>,
   status:  Option<String>,
   pending: Vec<Reaction>,
   authors: HashMap<u64, u64>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static SETTINGS: RefCell<Option<Settings>> = const { RefCell::new(None) };
   static WAITING: Flag<bool> = const { Flag::new(false) };
}

fn ids_in(text: &str) -> HashSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}

fn settings_from(options: &Options) -> Settings {
   Settings {
      place:   options.place,
      ignored: ids_in(&options.ignored),
   }
}

fn settings() -> Settings {
   SETTINGS.with_borrow_mut(|cached| {
      cached
         .get_or_insert_with(|| settings_from(&Options::load()))
         .clone()
   })
}

fn id(json: &Tree, key: &str) -> Option<u64> {
   json.field(key)?.as_id()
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

fn decode_base64(text: &str) -> Option<Vec<u8>> {
   let mut out = Vec::with_capacity(text.len() * 3 / 4);
   let mut buffer = 0u32;
   let mut bits = 0;
   for byte in text.bytes() {
      if byte == b'=' {
         break;
      }
      let value = match byte {
         b'A'..=b'Z' => byte - b'A',
         b'a'..=b'z' => byte - b'a' + 26,
         b'0'..=b'9' => byte - b'0' + 52,
         b'+' | b'-' => 62,
         b'/' | b'_' => 63,
         b'\n' | b'\r' | b' ' => continue,
         _ => return None,
      };
      buffer = (buffer << 6) | u32::from(value);
      bits += 6;
      if bits >= 8 {
         bits -= 8;
         out.push(u8::try_from((buffer >> bits) & 0xFF).ok()?);
      }
   }
   Some(out)
}

fn varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
   let mut value = 0u64;
   for shift in (0..64).step_by(7) {
      let byte = *bytes.get(*at)?;
      *at += 1;
      value |= u64::from(byte & 0x7F) << shift;
      if byte & 0x80 == 0 {
         return Some(value);
      }
   }
   None
}

fn field(bytes: &[u8], wanted: u64) -> Option<Option<&[u8]>> {
   let mut at = 0;
   let mut found = None;
   while at < bytes.len() {
      let key = varint(bytes, &mut at)?;
      let (number, wire) = (key >> 3, key & 7);
      match wire {
         0 => {
            varint(bytes, &mut at)?;
         },
         1 => at += 8,
         2 => {
            let length = usize::try_from(varint(bytes, &mut at)?).ok()?;
            let end = at.checked_add(length)?;
            let body = bytes.get(at..end)?;
            if number == wanted {
               found = Some(body);
            }
            at = end;
         },
         5 => at += 4,
         _ => return None,
      }
   }
   Some(found)
}

fn status_in(proto: &str) -> Option<Option<String>> {
   let bytes = decode_base64(proto)?;
   let Some(settings) = field(&bytes, STATUS_FIELD)? else {
      return Some(None);
   };
   let Some(wrapper) = field(settings, 1)? else {
      return Some(None);
   };
   let Some(text) = field(wrapper, 1)? else {
      return Some(None);
   };
   Some(Some(String::from_utf8_lossy(text).into_owned()))
}

fn learn_proto(json: &Tree) {
   let Some(settings) = json.at("settings") else {
      return;
   };
   if settings.id("type") != Some(1) {
      return;
   }
   let partial = json.truth("partial").unwrap_or(false);
   let Some(found) = settings.text("proto").and_then(|proto| status_in(&proto)) else {
      return;
   };
   match found {
      Some(status) => STATE.with_borrow_mut(|state| state.status = Some(status)),
      None if !partial => STATE.with_borrow_mut(|state| state.status = Some("online".to_owned())),
      None => {},
   }
}

fn learn_ready(json: &Tree) {
   let status = json
      .text("user_settings_proto")
      .and_then(|proto| status_in(&proto))
      .map(|found| found.unwrap_or_else(|| "online".to_owned()));
   let friends = json.at("relationships").map(|list| {
      list
         .items()
         .iter()
         .filter(|relation| relation.whole("type") == Some(FRIEND))
         .filter_map(|relation| {
            id(relation, "id").or_else(|| relation.at("user").and_then(|user| id(&user, "id")))
         })
         .collect::<HashSet<_>>()
   });
   STATE.with_borrow_mut(|state| {
      if status.is_some() {
         state.status = status;
      }
      if let Some(friends) = friends {
         state.friends = friends;
      }
   });
}

async fn load_friends() {
   let rows = match past::ask(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.type') FROM relationships".to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         app::note(&format!("reaction-notifier: no friends list yet: {err}"));
         return;
      },
   };
   let friends = rows
      .rows
      .iter()
      .filter(|row| cell_text(row.get(1)).and_then(|kind| kind.parse::<i64>().ok()) == Some(FRIEND))
      .filter_map(|row| cell_text(row.first())?.trim_start_matches('0').parse().ok())
      .collect::<HashSet<u64>>();
   STATE.with_borrow_mut(|state| state.friends.extend(friends));
}

async fn author_of(message: u64) -> Option<u64> {
   if let Some(known) = STATE.with_borrow(|state| state.authors.get(&message).copied()) {
      return Some(known);
   }
   let author = match past::message(message).await {
      Some(found) => found.author(),
      None => {
         let rows = past::ask(
            "SELECT json_extract(CAST(v AS TEXT), '$.author.id') FROM messages WHERE k LIKE ? LIMIT 1"
               .to_owned(),
            vec![format!("%:{message:020}")],
         )
         .await
         .ok()?;
         cell_text(rows.rows.first().and_then(|row| row.first()))?
            .parse()
            .ok()
      },
   }?;
   STATE.with_borrow_mut(|state| {
      if state.authors.len() > 500 {
         state.authors.clear();
      }
      state.authors.insert(message, author);
   });
   Some(author)
}

fn emoji_text(json: &Tree) -> String {
   let Some(emoji) = json.at("emoji") else {
      return "something".to_owned();
   };
   let name = emoji.text("name").filter(|name| !name.is_empty());
   match (id(&emoji, "id"), name) {
      (Some(_), Some(name)) => format!(":{name}:"),
      (None, Some(name)) => name,
      _ => "an emoji".to_owned(),
   }
}

async fn on_reaction(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   let (Some(user), Some(message), Some(channel)) = (
      id(json, "user_id"),
      id(json, "message_id"),
      id(json, "channel_id"),
   ) else {
      return;
   };
   if user == me {
      return;
   }
   let options = settings();
   if options.ignored.contains(&user) {
      return;
   }
   let in_dm = id(json, "guild_id").is_none();
   let wanted = match options.place {
      Where::Everywhere => true,
      Where::OnlyDms => in_dm,
      Where::DmsAndFriends => in_dm || STATE.with_borrow(|state| state.friends.contains(&user)),
   };
   if !wanted {
      return;
   }
   let author = match id(json, "message_author_id") {
      Some(author) => Some(author),
      None => author_of(message).await,
   };
   if author != Some(me) {
      return;
   }
   if STATE.with_borrow(|state| state.status.as_deref() == Some("dnd")) {
      return;
   }
   let reaction = Reaction {
      user,
      message,
      channel,
      emoji: emoji_text(json),
   };
   STATE.with_borrow_mut(|state| {
      if state.pending.len() < PENDING_LIMIT {
         state.pending.push(reaction);
      }
   });
   if !WAITING.replace(true) {
      app::later(Hook::Flush, 0);
   }
}

async fn person(user: u64) -> (String, Option<String>) {
   let rows = past::ask(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), \
       '$.username'), json_extract(CAST(v AS TEXT), '$.avatar') FROM users WHERE k = ? LIMIT 1"
         .to_owned(),
      vec![format!("{user:020}")],
   )
   .await
   .ok();
   let row = rows.as_ref().and_then(|rows| rows.rows.first());
   let name = row
      .and_then(|row| cell_text(row.first()).or_else(|| cell_text(row.get(1))))
      .unwrap_or_else(|| "Someone".to_owned());
   let avatar = row
      .and_then(|row| cell_text(row.get(2)))
      .map(|hash| format!("https://cdn.discordapp.com/avatars/{user}/{hash}.png?size=128"));
   (name, avatar)
}

async fn snippet(message: u64) -> Option<String> {
   let content = match past::message(message).await {
      Some(found) => found.content(),
      None => {
         let rows = past::ask(
            "SELECT json_extract(CAST(v AS TEXT), '$.content') FROM messages WHERE k LIKE ? LIMIT 1"
               .to_owned(),
            vec![format!("%:{message:020}")],
         )
         .await
         .ok()?;
         cell_text(rows.rows.first().and_then(|row| row.first()))
      },
   }?;
   let flat = content.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.is_empty() {
      return None;
   }
   if flat.chars().count() > SNIPPET_CHARS {
      let cut = flat.chars().take(SNIPPET_CHARS).collect::<String>();
      Some(format!("\u{201c}{}\u{2026}\u{201d}", cut.trim_end()))
   } else {
      Some(format!("\u{201c}{flat}\u{201d}"))
   }
}

fn unique<T: PartialEq + Clone>(items: impl Iterator<Item = T>) -> Vec<T> {
   let mut out = Vec::new();
   for item in items {
      if !out.contains(&item) {
         out.push(item);
      }
   }
   out
}

async fn flush() {
   app::sleep(GROUP_MS).await;
   WAITING.set(false);
   let batch = STATE.with_borrow_mut(|state| std::mem::take(&mut state.pending));
   if batch.is_empty() {
      return;
   }
   let people = unique(batch.iter().map(|reaction| reaction.user));
   let messages = unique(
      batch
         .iter()
         .map(|reaction| (reaction.message, reaction.channel)),
   );
   let emojis = unique(batch.iter().map(|reaction| reaction.emoji.clone()));
   let Some(&first) = people.first() else {
      return;
   };
   let (name, avatar) = person(first).await;
   let shown_emojis = emojis.iter().take(6).cloned().collect::<Vec<_>>().join(" ");
   let title = match (people.len(), messages.len()) {
      (1, 1) => format!("{name} reacted {shown_emojis} to your message"),
      (1, count) => format!("{name} reacted to {count} of your messages"),
      (2, 1) => format!("{name} and 1 other reacted to your message"),
      (others, 1) => format!("{name} and {} others reacted to your message", others - 1),
      (_, count) => format!("{} new reactions on {count} of your messages", batch.len()),
   };
   let body = if messages.len() == 1 {
      let text = snippet(messages[0].0).await;
      match (people.len() > 1, text) {
         (true, Some(text)) => Some(format!("{shown_emojis} \u{b7} {text}")),
         (true, None) => Some(shown_emojis),
         (false, text) => text,
      }
   } else {
      Some(shown_emojis)
   };
   match avatar {
      Some(url) => {
         screen::notify(
            &Note::new(&title, body.as_deref().unwrap_or_default())
               .with(&url, PictureShape::Circle),
         )
      },
      None => screen::notify(&Note::new(&title, body.as_deref().unwrap_or_default())),
   }
}

struct ReactionNotifier;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Sends you a notification when someone reacts to one of your messages",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReactionNotifier {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = vec![
         events::listen(Hook::Reaction, REACTION_ADD, all)
            .map_err(|_| "This Discord version doesn't tell plugins about reactions".to_owned())?,
      ];
      for (hook, event) in [
         (Hook::Ready, Event::Ready.name()),
         (Hook::Proto, Event::UserSettingsProtoUpdate.name()),
         (Hook::RelationAdd, Event::RelationshipAdd.name()),
         (Hook::RelationRemove, Event::RelationshipRemove.name()),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => {
               app::note(&format!(
                  "reaction-notifier: {event} is not followed: {err:?}"
               ))
            },
         }
      }
      SETTINGS.set(Some(settings_from(&Options::load())));
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      load_friends().await;
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Reaction => on_reaction(&json).await,
         Hook::Ready => learn_ready(&json),
         Hook::Proto => learn_proto(&json),
         Hook::RelationAdd => {
            if json.whole("type") == Some(FRIEND)
               && let Some(friend) = id(&json, "id")
            {
               STATE.with_borrow_mut(|state| state.friends.insert(friend));
            }
         },
         Hook::RelationRemove => {
            if let Some(user) = id(&json, "id") {
               STATE.with_borrow_mut(|state| state.friends.remove(&user));
            }
         },
         Hook::Flush => {},
      }
   }

   async fn later(tag: Hook, _id: u64) {
      if matches!(tag, Hook::Flush) {
         flush().await;
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      SETTINGS.set(Some(settings_from(&options)));
   }
}
