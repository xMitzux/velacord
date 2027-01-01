use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   Hold,
   Tree,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   names,
   past,
   past::Cell,
   screen,
   screen::{
      Note,
      PictureShape,
   },
   status,
   wording,
};

const REACTION_ADD: &str = "MESSAGE_REACTION_ADD";
const GROUP_MS: u32 = 10_000;
const SNIPPET_CHARS: usize = 80;
const PENDING_LIMIT: usize = 50;
const FRIEND: i64 = 1;

velacord_sdk::options! {
   place as "where" = one_of Where {
      Everywhere "Everywhere",
      *OnlyDms as "dms" "Only DMs",
      DmsAndFriends as "dmsFriends" "DMs and friends",
   },
      "Where",
      "Which reactions on your messages you get a notification for. DMs and friends also covers reactions from friends in servers";

   ignored as "users" = people,
      "People to ignore",
      "You never get a notification when these people react";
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
   friends: HashSet<u64>,
   status:  Option<String>,
   pending: Vec<Reaction>,
   authors: HashMap<u64, u64>,
}

velacord_sdk::memory! {
   STATE: State;
   SETTINGS: Option<Settings>;
   WAITING: Cell<bool>;
}

fn settings_from(options: &Options) -> Settings {
   Settings {
      place:   options.place,
      ignored: wording::ids(&options.ignored),
   }
}

fn settings() -> Settings {
   SETTINGS.with_borrow_mut(|cached| {
      cached
         .get_or_insert_with(|| settings_from(&Options::load()))
         .clone()
   })
}

fn learn_proto(json: &Tree) {
   if let Some(status) = status::after_change(json) {
      STATE.with_borrow_mut(|state| state.status = Some(status));
   }
}

fn learn_ready(json: &Tree) {
   let status = status::at_start(json);
   let friends = json.at("relationships").map(|list| {
      list
         .items()
         .iter()
         .filter(|relation| relation.whole("type") == Some(FRIEND))
         .filter_map(|relation| relation.id("id").or_else(|| relation.id("user/id")))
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
   if let Some(friends) = names::friends().await {
      STATE.with_borrow_mut(|state| {
         state.friends.extend(friends);
      });
   }
}

async fn who_wrote(message: u64) -> Option<u64> {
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
         rows
            .rows
            .first()
            .and_then(|row| row.first())
            .and_then(Cell::text)?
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
   match (emoji.id("id"), name) {
      (Some(_), Some(name)) => format!(":{name}:"),
      (None, Some(name)) => name,
      _ => "an emoji".to_owned(),
   }
}

async fn on_reaction(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   let (Some(user), Some(message), Some(channel)) =
      (json.id("user_id"), json.id("message_id"), json.channel())
   else {
      return;
   };
   if user == me {
      return;
   }
   let options = settings();
   if options.ignored.contains(&user) {
      return;
   }
   let in_dm = json.guild().is_none();
   let wanted = match options.place {
      Where::Everywhere => true,
      Where::OnlyDms => in_dm,
      Where::DmsAndFriends => in_dm || STATE.with_borrow(|state| state.friends.contains(&user)),
   };
   if !wanted {
      return;
   }
   let author = match json.id("message_author_id") {
      Some(author) => Some(author),
      None => who_wrote(message).await,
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
   let person = names::profile(user).await.unwrap_or_default();
   let name = person.name().unwrap_or_else(|| "Someone".to_owned());
   (name, person.picture())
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
         rows
            .rows
            .first()
            .and_then(|row| row.first())
            .and_then(Cell::text)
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
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReactionNotifier {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen(Hook::Reaction, REACTION_ADD, all)
         .needed("This Discord version doesn't tell plugins about reactions")?;
      events::watch([
         (Hook::Ready, Event::Ready.name()),
         (Hook::Proto, Event::UserSettingsProtoUpdate.name()),
         (Hook::RelationAdd, Event::RelationshipAdd.name()),
         (Hook::RelationRemove, Event::RelationshipRemove.name()),
      ]);
      SETTINGS.set(Some(settings_from(&Options::load())));
      load_friends().await;
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Reaction => on_reaction(&json).await,
         Hook::Ready if app::is_other_login(json) => {},
         Hook::Ready => learn_ready(&json),
         Hook::Proto => learn_proto(&json),
         Hook::RelationAdd => {
            if json.whole("type") == Some(FRIEND)
               && let Some(friend) = json.id("id")
            {
               STATE.with_borrow_mut(|state| state.friends.insert(friend));
            }
         },
         Hook::RelationRemove => {
            if let Some(user) = json.id("id") {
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

   async fn account(_user: u64) {
      STATE.with_borrow_mut(|state| state.friends.clear());
      load_friends().await;
   }
}
