use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   Tree,
   app,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Art,
      Drawing,
      Marker,
      Piece,
      Place,
      Symbol,
   },
   past,
   rest,
};

const MOST_KINDS: usize = 10;
const MOST_FACES: usize = 5;
const PILL_FACES: usize = 3;
const PAGE: u32 = 100;
const GAP_MS: u32 = 250;
const CACHE_LIMIT: usize = 2_000;
const AVATAR_SIZE: u32 = 32;
const EMOJI_SIZE: u32 = 48;
const BLANK: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="12"/></svg>"#;
const MUTED: u32 = 0xFF94_9BA4;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Row,
   Load,
   Changed,
}

#[derive(Clone)]
struct Kind {
   key:   String,
   name:  String,
   image: Option<String>,
   count: u64,
   burst: bool,
}

#[derive(Clone)]
struct Line {
   key:   String,
   name:  String,
   image: Option<String>,
   faces: Vec<String>,
   more:  u64,
}

#[derive(Default)]
struct State {
   hooks:     Vec<Listener>,
   decorator: Option<Marker>,
   in_pill:   bool,
   shown:     HashMap<u64, Vec<Line>>,
   queued:    HashSet<u64>,
   waiting:   VecDeque<u64>,
   working:   bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn encode(text: &str) -> String {
   let mut path = String::new();
   for letter in text.chars() {
      if letter.is_ascii_alphanumeric() || "-_.~:".contains(letter) {
         path.push(letter);
      } else {
         path.extend(
            letter
               .to_string()
               .bytes()
               .map(|byte| format!("%{byte:02X}")),
         );
      }
   }
   path
}

fn snowflake(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value
      .as_text()
      .and_then(|text| text.parse().ok())
      .or_else(|| value.as_id())
}

fn kinds(json: &Tree) -> Vec<Kind> {
   json
      .list("reactions")
      .iter()
      .filter_map(|reaction| {
         let emoji = reaction.at("emoji")?;
         let name = emoji.text("name").unwrap_or_default();
         let animated = emoji.truth("animated").unwrap_or(false);
         let (key, image) = match snowflake(emoji.at("id")) {
            Some(id) => {
               let ending = if animated { "gif" } else { "webp" };
               (
                  format!("{name}:{id}"),
                  Some(format!(
                     "https://cdn.discordapp.com/emojis/{id}.{ending}?size={EMOJI_SIZE}"
                  )),
               )
            },
            None if !name.is_empty() => (name.clone(), None),
            None => return None,
         };
         let details = reaction.at("count_details");
         let normal = details
            .as_ref()
            .and_then(|details| details.at("normal"))
            .and_then(|count| count.as_id());
         let burst = details
            .as_ref()
            .and_then(|details| details.at("burst"))
            .and_then(|count| count.as_id())
            .unwrap_or(0);
         let count = normal.unwrap_or_else(|| reaction.id("count").unwrap_or(0));
         Some(Kind {
            key,
            name,
            image,
            count,
            burst: normal == Some(0) && burst > 0,
         })
      })
      .collect()
}

fn avatar(user: &Tree) -> Option<String> {
   let id = snowflake(user.at("id"))?;
   Some(match user.text("avatar") {
      Some(hash) => {
         format!("https://cdn.discordapp.com/avatars/{id}/{hash}.png?size={AVATAR_SIZE}")
      },
      None => {
         format!(
            "https://cdn.discordapp.com/embed/avatars/{}.png",
            (id >> 22) % 6
         )
      },
   })
}

async fn faces(channel: u64, message: u64, kind: &Kind) -> Option<Vec<String>> {
   let path = format!(
      "/channels/{channel}/messages/{message}/reactions/{}?limit={PAGE}&type={}",
      encode(&kind.key),
      u8::from(kind.burst)
   );
   match rest::get(path).await {
      Ok(response) if response.status == 200 => {
         Some(
            response
               .body
               .tree()
               .map(|list| list.items())
               .unwrap_or_default()
               .iter()
               .filter_map(avatar)
               .collect(),
         )
      },
      Ok(response) => {
         app::note(&format!(
            "who-reacted: Discord answered {}",
            response.status
         ));
         None
      },
      Err(err) => {
         app::note(&format!("who-reacted: {err:?}"));
         None
      },
   }
}

async fn load(message: u64) {
   let Some(found) = past::message(message).await else {
      return;
   };
   let list = kinds(&found);
   let mut lines = Vec::new();
   if !list.is_empty()
      && list.len() <= MOST_KINDS
      && let Some(channel) = found.channel()
   {
      for kind in &list {
         if kind.count == 0 && !kind.burst {
            continue;
         }
         let Some(people) = faces(channel, message, kind).await else {
            app::sleep(GAP_MS).await;
            continue;
         };
         app::sleep(GAP_MS).await;
         if people.is_empty() {
            continue;
         }
         let total = kind
            .count
            .max(u64::try_from(people.len()).unwrap_or(u64::MAX));
         let shown = people.into_iter().take(MOST_FACES).collect::<Vec<_>>();
         lines.push(Line {
            key:   kind.key.clone(),
            name:  kind.name.clone(),
            image: kind.image.clone(),
            more:  total.saturating_sub(u64::try_from(shown.len()).unwrap_or(0)),
            faces: shown,
         });
      }
   }
   STATE.with_borrow_mut(|state| {
      if state.shown.len() >= CACHE_LIMIT {
         state.shown.clear();
      }
      state.shown.insert(message, lines);
      state.queued.remove(&message);
      if let Some(decorator) = &state.decorator {
         decorator.refresh(Some(message));
      }
   });
}

fn picture(url: &str) -> Symbol {
   Symbol {
      art:   Art::Still(BLANK.to_owned()),
      color: None,
      link:  Some(url.to_owned()),
   }
}

fn drawn(lines: &[Line]) -> Option<Drawing> {
   if lines.is_empty() {
      return None;
   }
   let mut pieces = Vec::new();
   for (at, line) in lines.iter().enumerate() {
      let gap = if at == 0 { "" } else { "  " };
      match &line.image {
         Some(url) => {
            if !gap.is_empty() {
               pieces.push(Piece {
                  text:    gap.to_owned(),
                  color:   None,
                  symbols: Vec::new(),
               });
            }
            pieces.push(Piece {
               text:    String::new(),
               color:   None,
               symbols: vec![picture(url)],
            });
         },
         None => {
            pieces.push(Piece {
               text:    format!("{gap}{}", line.name),
               color:   None,
               symbols: Vec::new(),
            });
         },
      }
      pieces.push(Piece {
         text:    String::new(),
         color:   None,
         symbols: line.faces.iter().map(|url| picture(url)).collect(),
      });
      if line.more > 0 {
         pieces.push(Piece {
            text:    format!("+{}", line.more),
            color:   Some(MUTED),
            symbols: Vec::new(),
         });
      }
   }
   Some(Drawing { pieces, wash: None })
}

fn in_pills(lines: &[Line]) -> Option<Drawing> {
   let pieces = lines
      .iter()
      .map(|line| {
         Piece {
            text:    line.key.clone(),
            color:   None,
            symbols: line
               .faces
               .iter()
               .take(PILL_FACES)
               .map(|url| picture(url))
               .collect(),
         }
      })
      .collect::<Vec<_>>();
   (!pieces.is_empty()).then_some(Drawing { pieces, wash: None })
}

fn forget(message: u64) {
   STATE.with_borrow_mut(|state| {
      if state.shown.remove(&message).is_some()
         && let Some(decorator) = &state.decorator
      {
         decorator.refresh(Some(message));
      }
   });
}

struct WhoReacted;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Shows the avatars of the people who reacted, right inside each reaction",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for WhoReacted {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for event in [
         "MESSAGE_REACTION_ADD",
         "MESSAGE_REACTION_REMOVE",
         "MESSAGE_REACTION_REMOVE_ALL",
         "MESSAGE_REACTION_REMOVE_EMOJI",
      ] {
         match events::listen(Hook::Changed, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("who-reacted: {event} is not tracked: {err:?}")),
         }
      }
      let (decorator, in_pill) = match marks::add(Hook::Row, Place::ReactionFaces, 0) {
         Ok(decorator) => (decorator, true),
         Err(_) => {
            (
               marks::add(Hook::Row, Place::MessageContent, 0)
                  .map_err(|err| err.name().to_owned())?,
               false,
            )
         },
      };
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.decorator = Some(decorator);
         state.in_pill = in_pill;
      });
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      STATE.with_borrow_mut(|state| {
         if let Some(lines) = state.shown.get(&id) {
            return if state.in_pill {
               in_pills(lines)
            } else {
               drawn(lines)
            };
         }
         if state.queued.insert(id) {
            state.waiting.push_back(id);
            if !state.working {
               state.working = true;
               app::later(Hook::Load, 0);
            }
         }
         None
      })
   }

   async fn later(tag: Hook, _id: u64) {
      if tag != Hook::Load {
         return;
      }
      while let Some(message) = STATE.with_borrow_mut(|state| {
         let next = state.waiting.pop_back();
         if next.is_none() {
            state.working = false;
         }
         next
      }) {
         load(message).await;
      }
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      if let Some(message) = snowflake(payload.at("message_id")) {
         forget(message);
      }
   }
}
