use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord_sdk::{
   Message,
   Tree,
   app,
   data::file_mark,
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
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
};

const FRIEND: u64 = 1;
const DM: u64 = 1;
const GROUP_DM: u64 = 3;
const NO_GUILD: &str = "00000000000000000000";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Updated,
   Friends,
   Channels,
   Loaded,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "groups",
      title = "Also group chats",
      about = "Blur pictures and videos from people who aren't your friends in group chats too",
      usual = true
   )]
   groups:  bool,
   #[option(
      key = "links",
      title = "Also linked pictures and videos",
      about = "Hide previews of picture and video links behind a spoiler too",
      usual = true
   )]
   links:   bool,
   #[option(
      key = "trusted",
      title = "People I trust",
      about = "People who aren't your friends but whose pictures you want to see right away",
      usual = "",
      ids = "people"
   )]
   trusted: String,
}

struct Cached {
   groups:  bool,
   links:   bool,
   trusted: HashSet<u64>,
}

impl From<Options> for Cached {
   fn from(options: Options) -> Self {
      Self {
         groups:  options.groups,
         links:   options.links,
         trusted: options
            .trusted
            .split(|letter: char| letter == ',' || letter.is_whitespace())
            .filter_map(|part| part.trim().parse().ok())
            .collect(),
      }
   }
}

#[derive(Default)]
struct State {
   options:   Option<Cached>,
   friends:   HashSet<u64>,
   direct:    HashSet<u64>,
   groups:    HashSet<u64>,
   loaded:    bool,
   hooks:     Vec<Listener>,
   responses: Vec<rest::Watch>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
}

async fn load() {
   let friends = match past::ask(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.type') FROM relationships".to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter(|row| {
               cell_text(row.get(1)).and_then(|kind| kind.parse::<u64>().ok()) == Some(FRIEND)
            })
            .filter_map(|row| cell_text(row.first())?.parse::<u64>().ok())
            .collect::<HashSet<_>>()
      },
      Err(err) => {
         app::warn(&format!("stranger-media-blur: reading friends: {err}"));
         return;
      },
   };
   let channels = past::ask(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.type') FROM channels WHERE k LIKE ?".to_owned(),
      vec![format!("{NO_GUILD}:%")],
   )
   .await
   .map(|rows| {
      rows
         .rows
         .iter()
         .filter_map(|row| {
            let id = cell_text(row.first())?
               .split(':')
               .nth(1)?
               .parse::<u64>()
               .ok()?;
            let kind = cell_text(row.get(1))?.parse::<u64>().ok()?;
            Some((id, kind))
         })
         .collect::<Vec<_>>()
   })
   .unwrap_or_default();
   STATE.with_borrow_mut(|state| {
      state.friends = friends;
      for (id, kind) in channels {
         match kind {
            DM => {
               state.direct.insert(id);
            },
            GROUP_DM => {
               state.groups.insert(id);
            },
            _ => {},
         }
      }
      state.loaded = true;
   });
}

fn is_media(attachment: &Tree) -> bool {
   attachment.text("content_type").is_some_and(|kind| {
      let kind = kind.to_ascii_lowercase();
      kind.starts_with("image/") || kind.starts_with("video/")
   })
}

fn wrap_link(message: &Message, url: &str) -> bool {
   let Some(content) = message.content() else {
      return false;
   };
   if url.is_empty()
      || !content.contains(url)
      || content.contains(&format!("||{url}||"))
      || content.contains(&format!("|| {url} ||"))
   {
      return false;
   }
   message
      .put_text(
         "content",
         &content
            .split(url)
            .collect::<Vec<_>>()
            .join(&format!("|| {url} ||")),
      )
      .is_ok()
}

fn hide(message: &Message, links: bool) {
   for attachment in message.list("attachments") {
      let flags = attachment.marks();
      if is_media(&attachment) && !(flags & file_mark::SPOILER != 0) {
         if let Err(err) = attachment.set_marks(flags | file_mark::SPOILER) {
            app::warn(&format!("stranger-media-blur: hiding a picture: {err:?}"));
         }
      }
   }
   if links {
      let urls = message
         .list("embeds")
         .iter()
         .filter(|embed| {
            embed.at("image").is_some()
               || embed.at("video").is_some()
               || embed.at("thumbnail").is_some()
               || embed
                  .text("type")
                  .is_some_and(|kind| kind == "image" || kind == "gifv" || kind == "video")
         })
         .filter_map(|embed| embed.text("url"))
         .collect::<Vec<_>>();
      for url in urls {
         wrap_link(message, &url);
      }
   }
   for snapshot in message.list("message_snapshots/*/message") {
      hide(&snapshot, links);
   }
}

fn stranger_place(channel: Option<u64>, kind: Option<u64>) -> Option<bool> {
   STATE.with_borrow(|state| {
      let options = state.options.as_ref()?;
      if !state.loaded {
         return None;
      }
      let kind = kind.or_else(|| {
         let channel = channel?;
         if state.direct.contains(&channel) {
            Some(DM)
         } else if state.groups.contains(&channel) {
            Some(GROUP_DM)
         } else {
            None
         }
      })?;
      match kind {
         DM => Some(options.links),
         GROUP_DM if options.groups => Some(options.links),
         _ => None,
      }
   })
}

fn untrusted(author: Option<u64>) -> bool {
   let Some(author) = author else {
      return false;
   };
   if Some(author) == app::me() {
      return false;
   }
   STATE.with_borrow(|state| {
      !state.friends.contains(&author)
         && !state
            .options
            .as_ref()
            .is_some_and(|options| options.trusted.contains(&author))
   })
}

fn check(message: &Message, kind: Option<u64>) {
   let Some(links) = stranger_place(message.channel(), kind) else {
      return;
   };
   let author = message.author();
   if untrusted(author) {
      hide(message, links);
   }
}

fn remember_channel(json: &Tree) {
   if json.at("guild_id").is_some() {
      return;
   }
   let (Some(id), Some(kind)) = (json.id("id"), json.id("type")) else {
      return;
   };
   STATE.with_borrow_mut(|state| {
      match kind {
         DM => {
            state.direct.insert(id);
         },
         GROUP_DM => {
            state.groups.insert(id);
         },
         _ => {},
      }
   });
}

struct StrangerMediaBlur;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Hides pictures and videos in direct messages from people who aren't your friends behind a spoiler until you click them",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerMediaBlur {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = vec![
         events::listen_first(Hook::Created, Event::MessageCreate, all)?,
         events::listen_first(Hook::Updated, Event::MessageUpdate, all)?,
      ];
      for (hook, event) in [
         (Hook::Friends, "RELATIONSHIP_ADD"),
         (Hook::Friends, "RELATIONSHIP_REMOVE"),
         (Hook::Channels, Event::ChannelCreate.name()),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("stranger-media-blur: no {event}: {err:?}")),
         }
      }
      let responses = vec![rest::hold_answers(
         Hook::Loaded,
         &Route::to(Endpoint::Messages).only(Method::Get),
      )];
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.responses = responses;
         state.options = Some(Options::load().into());
      });
      load().await;
      Ok(())
   }

   fn passes(tag: Hook, payload: &Heard) -> bool {
      if matches!(tag, Hook::Created | Hook::Updated)
         && payload.guild().is_none()
         && let Some(message) = payload.message()
      {
         let kind = payload.id("channel_type");
         check(&message, kind);
      }
      true
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Channels => remember_channel(&json),
         Hook::Friends => {
            let Some(user) = json.id("id") else {
               return;
            };
            let friend =
               payload.name.clone() == "RELATIONSHIP_ADD" && json.id("type") == Some(FRIEND);
            STATE.with_borrow_mut(|state| {
               if friend {
                  state.friends.insert(user);
               } else if payload.name.clone() == "RELATIONSHIP_REMOVE" {
                  state.friends.remove(&user);
               }
            });
         },
         _ => {},
      }
   }

   async fn held(tag: Hook, request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if tag != Hook::Loaded || !(200..300).contains(&status) {
         return None;
      }
      for message in body.messages() {
         if message.channel().is_none() && request.channel.is_some() {
            if let Some(links) = stranger_place(request.channel, None)
               && untrusted(message.author())
            {
               hide(&message, links);
            }
            continue;
         }
         check(&message, None);
      }
      None
   }

   async fn account(_user: u64) {
      STATE.with_borrow_mut(|state| {
         state.loaded = false;
         state.direct.clear();
         state.groups.clear();
      });
      load().await;
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.options = Some(options.into()));
   }
}
