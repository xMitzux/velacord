mod cover;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use exports::velacord::plugin::{
   discord_write_handler::RequestVerdict,
   rewrite_handler::Verdict,
};
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
   },
   discord_write::{
      intercept_requests,
      intercept_responses,
   },
   entities::{
      Attachment,
      AttachmentFlags,
      Body,
      EditError,
      Embed,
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

const MOST_EDITABLE: usize = 500;
const RESTRICTED_CHANNELS: &str =
   "SELECT substr(k, 22) FROM channels WHERE json_extract(CAST(v AS TEXT), '$.nsfw') = 1";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Arriving,
   Channels,
   Loading,
   Editing,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "blurImages",
      title = "Blur images",
      description = "Cover pictures and the preview pictures of links in age-restricted channels until you click them",
      default = true
   )]
   blur_images:         bool,
   #[setting(
      key = "blurVideos",
      title = "Blur videos",
      description = "Cover videos and links with a video preview in age-restricted channels until you click them",
      default = true
   )]
   blur_videos:         bool,
   #[setting(
      key = "blurGifs",
      title = "Blur GIFs",
      description = "Cover GIF files and GIFs from the GIF picker in age-restricted channels until you click them",
      default = true
   )]
   blur_gifs:           bool,
   #[setting(
      key = "ignoreOwnMessages",
      title = "Ignore your own messages",
      description = "What you post yourself stays visible for you",
      default = false
   )]
   ignore_own_messages: bool,
}

#[derive(Clone, Copy)]
enum Media {
   Picture,
   Video,
   Gif,
}

impl Options {
   const fn covers(&self, media: Media) -> bool {
      match media {
         Media::Picture => self.blur_images,
         Media::Video => self.blur_videos,
         Media::Gif => self.blur_gifs,
      }
   }
}

#[derive(Default)]
struct State {
   restricted:    HashSet<u64>,
   covered:       HashMap<u64, Vec<String>>,
   order:         VecDeque<u64>,
   subscriptions: Vec<Subscription>,
   interceptors:  Vec<Interceptor>,
}

impl State {
   fn remember(&mut self, message: u64, parts: Vec<String>) {
      if self.covered.insert(message, parts).is_none() {
         self.order.push_back(message);
      }
      if self.order.len() > MOST_EDITABLE
         && let Some(oldest) = self.order.pop_front()
      {
         self.covered.remove(&oldest);
      }
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn media_by_ending(name: &str) -> Option<Media> {
   let (_, ending) = name.rsplit_once('.')?;
   match ending.to_ascii_lowercase().as_str() {
      "gif" => Some(Media::Gif),
      "png" | "jpg" | "jpeg" | "webp" | "avif" | "bmp" => Some(Media::Picture),
      "mp4" | "webm" | "mov" | "mkv" | "m4v" => Some(Media::Video),
      _ => None,
   }
}

fn media_of_file(file: &Attachment) -> Option<Media> {
   let kind = file.content_type().unwrap_or_default().to_ascii_lowercase();
   if kind.starts_with("image/gif") {
      Some(Media::Gif)
   } else if kind.starts_with("image/") {
      Some(Media::Picture)
   } else if kind.starts_with("video/") {
      Some(Media::Video)
   } else {
      media_by_ending(&file.filename()?)
   }
}

fn media_of_preview(embed: &Embed) -> Option<Media> {
   if embed.kind().as_deref() == Some("gifv") {
      return Some(Media::Gif);
   }
   if embed.video().is_some() {
      return Some(Media::Video);
   }
   let picture = embed.image().or_else(|| embed.thumbnail())?;
   let link = picture.url().unwrap_or_default();
   let page = link.split(['?', '#']).next().unwrap_or_default();
   match media_by_ending(page) {
      Some(Media::Gif) => Some(Media::Gif),
      _ => Some(Media::Picture),
   }
}

fn cover_part(part: &Message, options: &Options) -> Result<Vec<String>, EditError> {
   for file in part.attachments() {
      if media_of_file(&file).is_some_and(|media| options.covers(media)) {
         file.set_flags(file.flags() | AttachmentFlags::IS_SPOILER)?;
      }
   }
   let previews = part
      .embeds()
      .iter()
      .filter(|embed| media_of_preview(embed).is_some_and(|media| options.covers(media)))
      .map(|embed| embed.url().unwrap_or_default())
      .collect::<Vec<_>>();
   if previews.is_empty() {
      return Ok(Vec::new());
   }
   let content = part.content().unwrap_or_default();
   let Some(covered) = cover::cover_links(&content, &previews) else {
      return Ok(Vec::new());
   };
   part.set_content(&covered.text)?;
   Ok(covered.parts)
}

fn cover_message(message: &Message, options: &Options) -> Result<(), EditError> {
   let is_restricted = message
      .channel()
      .is_some_and(|channel| STATE.with_borrow(|state| state.restricted.contains(&channel)));
   if !is_restricted {
      return Ok(());
   }
   let author = message.author().and_then(|author| author.id());
   let is_mine = author.is_some() && author == current_user();
   if is_mine && options.ignore_own_messages {
      return Ok(());
   }
   for forwarded in message.snapshots() {
      cover_part(&forwarded, options)?;
   }
   let parts = cover_part(message, options)?;
   if is_mine
      && !parts.is_empty()
      && let Some(id) = message.id()
   {
      STATE.with_borrow_mut(|state| state.remember(id, parts));
   }
   Ok(())
}

fn cover_and_log(message: &Message, options: &Options) {
   if let Err(err) = cover_message(message, options) {
      write(Level::Warn, &format!("blur-nsfw: a message was not covered: {}", err.name()));
   }
}

fn id_in(cell: &Cell) -> Option<u64> {
   match cell {
      Cell::Text(text) => text.parse().ok(),
      Cell::Integer(number) => u64::try_from(*number).ok(),
      _ => None,
   }
}

async fn load_restricted_channels() {
   match sql(RESTRICTED_CHANNELS.to_owned(), Vec::new()).await {
      Ok(found) => {
         let ids = found.rows.iter().filter_map(|row| id_in(row.first()?)).collect::<Vec<_>>();
         STATE.with_borrow_mut(|state| state.restricted.extend(ids));
      },
      Err(err) => write(Level::Warn, &format!("blur-nsfw: the saved channels could not be read: {err}")),
   }
}

struct BlurNsfw;

#[velacord_sdk::plugin(
   grants: [rewrite, discord_write],
   description: "Covers every picture, video and GIF in age-restricted channels until you click it, whatever is in it",
   version: "0.3.2",
   author: "Velacord",
   enabled: false,
   tags: Hook,
   settings: Options,
)]
impl Plugin for BlurNsfw {
   async fn init() -> Result<(), String> {
      let everywhere = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut subscriptions = vec![
         intercept(Hook::Arriving.into(), Event::MessageCreate.name(), everywhere)?,
         intercept(Hook::Arriving.into(), Event::MessageUpdate.name(), everywhere)?,
      ];
      for event in [Event::Ready, Event::GuildCreate, Event::ChannelCreate, Event::ChannelUpdate] {
         match subscribe(Hook::Channels.into(), event.name(), everywhere) {
            Ok(subscription) => subscriptions.push(subscription),
            Err(err) => write(Level::Warn, &format!("blur-nsfw: no {} events: {}", event.name(), err.name())),
         }
      }
      let loading = |api: Api| {
         intercept_responses(Hook::Loading.into(), &Route {
            method:   Some(Method::Get),
            endpoint: api.into(),
         })
      };
      let editing = intercept_requests(Hook::Editing.into(), &Route {
         method:   Some(Method::Patch),
         endpoint: Api::Message.into(),
      });
      STATE.with_borrow_mut(|state| {
         state.subscriptions = subscriptions;
         state.interceptors = vec![loading(Api::Messages), loading(Api::Pins), loading(Api::Search), editing];
      });
      load_restricted_channels().await;
      Ok(())
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let channels = payload.channels();
      STATE.with_borrow_mut(|state| {
         for channel in &channels {
            let Some(id) = channel.id() else {
               continue;
            };
            if channel.nsfw() {
               state.restricted.insert(id);
            } else {
               state.restricted.remove(&id);
            }
         }
      });
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      if let Some(message) = payload.message() {
         cover_and_log(&message, &Options::load());
      }
      Verdict::Keep
   }

   async fn discord_rewrite_response(_tag: Hook, _request: Request, status: u16, body: &Body) -> Option<Response> {
      if (200..300).contains(&status) {
         let options = Options::load();
         for message in body.messages() {
            cover_and_log(&message, &options);
         }
      }
      None
   }

   fn discord_request(_tag: Hook, request: Request, body: &Body) -> RequestVerdict {
      let parts = request
         .message
         .and_then(|id| STATE.with_borrow(|state| state.covered.get(&id).cloned()));
      let Some(parts) = parts else {
         return RequestVerdict::Keep;
      };
      for message in body.messages() {
         let Some(typed) = message.content() else {
            continue;
         };
         let sent = cover::uncover(&typed, &parts);
         if sent != typed
            && let Err(err) = message.set_content(&sent)
         {
            write(Level::Warn, &format!("blur-nsfw: an edit kept its spoiler marks: {}", err.name()));
         }
      }
      RequestVerdict::Keep
   }
}
