use std::{
   cell::RefCell,
   collections::HashSet,
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::{
      Attachment,
      AttachmentFlags,
      Body,
      Message,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   log::{
      Level,
      write,
   },
   rewrite::intercept,
   stores::{
      Cell,
      sql,
   },
};
use velacord_sdk::{
   Api,
   Event,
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "groups",
      title = "Also group chats",
      description = "Blur pictures and videos from people who aren't your friends in group chats too",
      default = true
   )]
   groups:  bool,
   #[setting(
      key = "links",
      title = "Also linked pictures and videos",
      description = "Hide previews of picture and video links behind a spoiler too",
      default = true
   )]
   links:   bool,
   #[setting(
      key = "trusted",
      title = "People I trust",
      description = "People who aren't your friends but whose pictures you want to see right away",
      default = "",
      ids = "users"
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
   hooks:     Vec<Subscription>,
   responses: Vec<Interceptor>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

async fn load() {
   let friends = match sql(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.type') FROM relationships".to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows
         .rows
         .iter()
         .filter(|row| cell_text(row.get(1)).and_then(|kind| kind.parse::<u64>().ok()) == Some(FRIEND))
         .filter_map(|row| cell_text(row.first())?.parse::<u64>().ok())
         .collect::<HashSet<_>>(),
      Err(err) => {
         write(Level::Warn, &format!("stranger-media-blur: reading friends: {err}"));
         return;
      },
   };
   let channels = sql(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.type') FROM channels WHERE k LIKE ?".to_owned(),
      vec![format!("{NO_GUILD}:%")],
   )
   .await
   .map(|rows| {
      rows
         .rows
         .iter()
         .filter_map(|row| {
            let id = cell_text(row.first())?.split(':').nth(1)?.parse::<u64>().ok()?;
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

fn is_media(attachment: &Attachment) -> bool {
   attachment.content_type().is_some_and(|kind| {
      let kind = kind.to_ascii_lowercase();
      kind.starts_with("image/") || kind.starts_with("video/")
   })
}

fn wrap_link(message: &Message, url: &str) -> bool {
   let Some(content) = message.content() else {
      return false;
   };
   if url.is_empty() || !content.contains(url) || content.contains(&format!("||{url}||")) || content.contains(&format!("|| {url} ||")) {
      return false;
   }
   message
      .set_content(&content.split(url).collect::<Vec<_>>().join(&format!("|| {url} ||")))
      .is_ok()
}

fn hide(message: &Message, links: bool) {
   for attachment in message.attachments() {
      let flags = attachment.flags();
      if is_media(&attachment) && !flags.contains(AttachmentFlags::IS_SPOILER) {
         if let Err(err) = attachment.set_flags(flags | AttachmentFlags::IS_SPOILER) {
            write(Level::Warn, &format!("stranger-media-blur: hiding a picture: {err:?}"));
         }
      }
   }
   if links {
      let urls = message
         .embeds()
         .iter()
         .filter(|embed| {
            embed.image().is_some()
               || embed.video().is_some()
               || embed.thumbnail().is_some()
               || embed.kind().is_some_and(|kind| kind == "image" || kind == "gifv" || kind == "video")
         })
         .filter_map(|embed| embed.url())
         .collect::<Vec<_>>();
      for url in urls {
         wrap_link(message, &url);
      }
   }
   for snapshot in message.snapshots() {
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
   if Some(author) == current_user() {
      return false;
   }
   STATE.with_borrow(|state| {
      !state.friends.contains(&author)
         && !state.options.as_ref().is_some_and(|options| options.trusted.contains(&author))
   })
}

fn check(message: &Message, kind: Option<u64>) {
   let Some(links) = stranger_place(message.channel(), kind) else {
      return;
   };
   let author = message.author().and_then(|user| user.id());
   if untrusted(author) {
      hide(message, links);
   }
}

fn remember_channel(json: &velacord::plugin::json::Value) {
   if json.get("guild_id").is_some() {
      return;
   }
   let (Some(id), Some(kind)) = (
      json.get("id").and_then(|id| id.unsigned()),
      json.get("type").and_then(|kind| kind.unsigned()),
   ) else {
      return;
   };
   STATE.with_borrow_mut(|state| match kind {
      DM => {
         state.direct.insert(id);
      },
      GROUP_DM => {
         state.groups.insert(id);
      },
      _ => {},
   });
}

struct StrangerMediaBlur;

#[velacord_sdk::plugin(
   grants: [rewrite, discord_write],
   settings: Options,
   tags: Hook,
   description: "Hides pictures and videos in direct messages from people who aren't your friends behind a spoiler until you click them",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerMediaBlur {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![
         intercept(Hook::Created.into(), Event::MessageCreate.name(), all)?,
         intercept(Hook::Updated.into(), Event::MessageUpdate.name(), all)?,
      ];
      for (hook, event) in [
         (Hook::Friends, "RELATIONSHIP_ADD"),
         (Hook::Friends, "RELATIONSHIP_REMOVE"),
         (Hook::Channels, Event::ChannelCreate.name()),
      ] {
         match subscribe(hook.into(), event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("stranger-media-blur: no {event}: {err:?}")),
         }
      }
      let responses = vec![intercept_responses(Hook::Loaded.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      })];
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.responses = responses;
         state.options = Some(Options::load().into());
      });
      load().await;
      Ok(())
   }

   fn rewrite(tag: Hook, payload: &Payload) -> Verdict {
      if matches!(tag, Hook::Created | Hook::Updated) && payload.guild().is_none() && let Some(message) = payload.message() {
         let kind = payload.json().get("channel_type").and_then(|kind| kind.unsigned());
         check(&message, kind);
      }
      Verdict::Keep
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::Channels => remember_channel(&json),
         Hook::Friends => {
            let Some(user) = json.get("id").and_then(|id| id.unsigned()) else {
               return;
            };
            let friend = payload.event() == "RELATIONSHIP_ADD"
               && json.get("type").and_then(|kind| kind.unsigned()) == Some(FRIEND);
            STATE.with_borrow_mut(|state| {
               if friend {
                  state.friends.insert(user);
               } else if payload.event() == "RELATIONSHIP_REMOVE" {
                  state.friends.remove(&user);
               }
            });
         },
         _ => {},
      }
   }

   async fn discord_rewrite_response(tag: Hook, request: Request, status: u16, body: &Body) -> Option<Response> {
      if tag != Hook::Loaded || !(200..300).contains(&status) {
         return None;
      }
      for message in body.messages() {
         if message.channel().is_none() && request.channel.is_some() {
            if let Some(links) = stranger_place(request.channel, None)
               && untrusted(message.author().and_then(|user| user.id()))
            {
               hide(&message, links);
            }
            continue;
         }
         check(&message, None);
      }
      None
   }

   async fn account_switched(_user: u64) {
      STATE.with_borrow_mut(|state| {
         state.loaded = false;
         state.direct.clear();
         state.groups.clear();
      });
      load().await;
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.options = Some(options.into()));
   }
}
