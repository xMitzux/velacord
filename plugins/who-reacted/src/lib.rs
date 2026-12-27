use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord::plugin::{
   discord::get,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      defer,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   stores::find_message,
   ui::{
      Decorator,
      Glyph,
      GlyphArt,
      Piece,
      Rendered,
      decorate,
   },
};
use velacord_sdk::Decoration;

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
   hooks:     Vec<Subscription>,
   decorator: Option<Decorator>,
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
         path.extend(letter.to_string().bytes().map(|byte| format!("%{byte:02X}")));
      }
   }
   path
}

fn snowflake(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.text().and_then(|text| text.parse().ok()).or_else(|| value.unsigned())
}

fn kinds(json: &Value) -> Vec<Kind> {
   json.get("reactions")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .filter_map(|reaction| {
         let emoji = reaction.get("emoji")?;
         let name = emoji.get("name").and_then(|name| name.text()).unwrap_or_default();
         let animated = emoji.get("animated").and_then(|flag| flag.boolean()).unwrap_or(false);
         let (key, image) = match snowflake(emoji.get("id")) {
            Some(id) => {
               let ending = if animated { "gif" } else { "webp" };
               (
                  format!("{name}:{id}"),
                  Some(format!("https://cdn.discordapp.com/emojis/{id}.{ending}?size={EMOJI_SIZE}")),
               )
            },
            None if !name.is_empty() => (name.clone(), None),
            None => return None,
         };
         let details = reaction.get("count_details");
         let normal = details
            .as_ref()
            .and_then(|details| details.get("normal"))
            .and_then(|count| count.unsigned());
         let burst = details
            .as_ref()
            .and_then(|details| details.get("burst"))
            .and_then(|count| count.unsigned())
            .unwrap_or(0);
         let count = normal.unwrap_or_else(|| reaction.get("count").and_then(|count| count.unsigned()).unwrap_or(0));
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

fn avatar(user: &Value) -> Option<String> {
   let id = snowflake(user.get("id"))?;
   Some(match user.get("avatar").and_then(|hash| hash.text()) {
      Some(hash) => format!("https://cdn.discordapp.com/avatars/{id}/{hash}.png?size={AVATAR_SIZE}"),
      None => format!("https://cdn.discordapp.com/embed/avatars/{}.png", (id >> 22) % 6),
   })
}

async fn faces(channel: u64, message: u64, kind: &Kind) -> Option<Vec<String>> {
   let path = format!(
      "/channels/{channel}/messages/{message}/reactions/{}?limit={PAGE}&type={}",
      encode(&kind.key),
      u8::from(kind.burst)
   );
   match get(path).await {
      Ok(response) if response.status == 200 => {
         Some(
            Value::parse(&response.body)
               .map(|list| list.items())
               .unwrap_or_default()
               .iter()
               .filter_map(avatar)
               .collect(),
         )
      },
      Ok(response) => {
         write(Level::Info, &format!("who-reacted: Discord answered {}", response.status));
         None
      },
      Err(err) => {
         write(Level::Info, &format!("who-reacted: {err:?}"));
         None
      },
   }
}

async fn load(message: u64) {
   let Some(found) = find_message(message).await else {
      return;
   };
   let json = found.json();
   let list = kinds(&json);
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
            sleep(GAP_MS).await;
            continue;
         };
         sleep(GAP_MS).await;
         if people.is_empty() {
            continue;
         }
         let total = kind.count.max(u64::try_from(people.len()).unwrap_or(u64::MAX));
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
         decorator.invalidate(Some(message));
      }
   });
}

fn picture(url: &str) -> Glyph {
   Glyph {
      art:   GlyphArt::Svg(BLANK.to_owned()),
      color: None,
      uri:   Some(url.to_owned()),
   }
}

fn drawn(lines: &[Line]) -> Option<Rendered> {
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
                  text:  gap.to_owned(),
                  color: None,
                  icons: Vec::new(),
               });
            }
            pieces.push(Piece {
               text:  String::new(),
               color: None,
               icons: vec![picture(url)],
            });
         },
         None => {
            pieces.push(Piece {
               text:  format!("{gap}{}", line.name),
               color: None,
               icons: Vec::new(),
            });
         },
      }
      pieces.push(Piece {
         text:  String::new(),
         color: None,
         icons: line.faces.iter().map(|url| picture(url)).collect(),
      });
      if line.more > 0 {
         pieces.push(Piece {
            text:  format!("+{}", line.more),
            color: Some(MUTED),
            icons: Vec::new(),
         });
      }
   }
   Some(Rendered {
      pieces,
      tint: None,
   })
}

fn in_pills(lines: &[Line]) -> Option<Rendered> {
   let pieces = lines
      .iter()
      .map(|line| {
         Piece {
            text:  line.key.clone(),
            color: None,
            icons: line
               .faces
               .iter()
               .take(PILL_FACES)
               .map(|url| picture(url))
               .collect(),
         }
      })
      .collect::<Vec<_>>();
   (!pieces.is_empty()).then_some(Rendered { pieces, tint: None })
}

fn forget(message: u64) {
   STATE.with_borrow_mut(|state| {
      if state.shown.remove(&message).is_some()
         && let Some(decorator) = &state.decorator
      {
         decorator.invalidate(Some(message));
      }
   });
}

struct WhoReacted;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read],
   tags: Hook,
   description: "Shows the avatars of the people who reacted, right inside each reaction",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for WhoReacted {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for event in [
         "MESSAGE_REACTION_ADD",
         "MESSAGE_REACTION_REMOVE",
         "MESSAGE_REACTION_REMOVE_ALL",
         "MESSAGE_REACTION_REMOVE_EMOJI",
      ] {
         match subscribe(Hook::Changed.into(), event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("who-reacted: {event} is not tracked: {err:?}")),
         }
      }
      let (decorator, in_pill) =
         match decorate(Hook::Row.into(), Decoration::ReactionFaces.name(), 0) {
            Ok(decorator) => (decorator, true),
            Err(_) => {
               (
                  decorate(Hook::Row.into(), Decoration::MessageContent.name(), 0)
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

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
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
               defer(Hook::Load.into(), 0);
            }
         }
         None
      })
   }

   async fn deferred(tag: Hook, _id: u64) {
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

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      if let Some(message) = snowflake(payload.json().get("message_id")) {
         forget(message);
      }
   }
}
