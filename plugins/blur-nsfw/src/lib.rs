mod cover;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   Message,
   Tree,
   Trouble,
   Verdict,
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

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "blurImages",
      title = "Blur images",
      about = "Cover pictures and the preview pictures of links in age-restricted channels until you click them",
      usual = true
   )]
   blur_images:         bool,
   #[option(
      key = "blurVideos",
      title = "Blur videos",
      about = "Cover videos and links with a video preview in age-restricted channels until you click them",
      usual = true
   )]
   blur_videos:         bool,
   #[option(
      key = "blurGifs",
      title = "Blur GIFs",
      about = "Cover GIF files and GIFs from the GIF picker in age-restricted channels until you click them",
      usual = true
   )]
   blur_gifs:           bool,
   #[option(
      key = "ignoreOwnMessages",
      title = "Ignore your own messages",
      about = "What you post yourself stays visible for you",
      usual = false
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
   subscriptions: Vec<Listener>,
   interceptors:  Vec<rest::Watch>,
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

fn media_of_file(file: &Tree) -> Option<Media> {
   let kind = file
      .text("content_type")
      .unwrap_or_default()
      .to_ascii_lowercase();
   if kind.starts_with("image/gif") {
      Some(Media::Gif)
   } else if kind.starts_with("image/") {
      Some(Media::Picture)
   } else if kind.starts_with("video/") {
      Some(Media::Video)
   } else {
      media_by_ending(&file.text("filename")?)
   }
}

fn media_of_preview(embed: &Tree) -> Option<Media> {
   if embed.text("type").as_deref() == Some("gifv") {
      return Some(Media::Gif);
   }
   if embed.at("video").is_some() {
      return Some(Media::Video);
   }
   let picture = embed.at("image").or_else(|| embed.at("thumbnail"))?;
   let link = picture.text("url").unwrap_or_default();
   let page = link.split(['?', '#']).next().unwrap_or_default();
   match media_by_ending(page) {
      Some(Media::Gif) => Some(Media::Gif),
      _ => Some(Media::Picture),
   }
}

fn cover_part(part: &Message, options: &Options) -> Result<Vec<String>, Trouble> {
   for file in part.list("attachments") {
      if media_of_file(&file).is_some_and(|media| options.covers(media)) {
         file.set_marks(file.marks() | file_mark::SPOILER)?;
      }
   }
   let previews = part
      .list("embeds")
      .iter()
      .filter(|embed| media_of_preview(embed).is_some_and(|media| options.covers(media)))
      .map(|embed| embed.text("url").unwrap_or_default())
      .collect::<Vec<_>>();
   if previews.is_empty() {
      return Ok(Vec::new());
   }
   let content = part.content().unwrap_or_default();
   let Some(covered) = cover::cover_links(&content, &previews) else {
      return Ok(Vec::new());
   };
   part.put_text("content", &covered.text)?;
   Ok(covered.parts)
}

fn cover_message(message: &Message, options: &Options) -> Result<(), Trouble> {
   let is_restricted = message
      .channel()
      .is_some_and(|channel| STATE.with_borrow(|state| state.restricted.contains(&channel)));
   if !is_restricted {
      return Ok(());
   }
   let author = message.author();
   let is_mine = author.is_some() && author == app::me();
   if is_mine && options.ignore_own_messages {
      return Ok(());
   }
   for forwarded in message.list("message_snapshots/*/message") {
      cover_part(&forwarded, options)?;
   }
   let parts = cover_part(message, options)?;
   if is_mine
      && !parts.is_empty()
      && let Some(id) = message.id("id")
   {
      STATE.with_borrow_mut(|state| state.remember(id, parts));
   }
   Ok(())
}

fn cover_and_log(message: &Message, options: &Options) {
   if let Err(err) = cover_message(message, options) {
      app::warn(&format!(
         "blur-nsfw: a message was not covered: {}",
         err.name()
      ));
   }
}

fn id_in(cell: &Cell) -> Option<u64> {
   match cell {
      Cell::Text(text) => text.parse().ok(),
      Cell::Whole(number) => u64::try_from(*number).ok(),
      _ => None,
   }
}

async fn load_restricted_channels() {
   match past::ask(RESTRICTED_CHANNELS.to_owned(), Vec::new()).await {
      Ok(found) => {
         let ids = found
            .rows
            .iter()
            .filter_map(|row| id_in(row.first()?))
            .collect::<Vec<_>>();
         STATE.with_borrow_mut(|state| state.restricted.extend(ids));
      },
      Err(err) => {
         app::warn(&format!(
            "blur-nsfw: the saved channels could not be read: {err}"
         ))
      },
   }
}

struct BlurNsfw;

#[velacord_sdk::plugin(
   description: "Covers every picture, video and GIF in age-restricted channels until you click it, whatever is in it",
   version: "0.3.3",
   author: "Velacord",
   enabled: false,
   tags: Hook,
   options: Options,
)]
impl Plugin for BlurNsfw {
   async fn start() -> Result<(), String> {
      let everywhere = Only::ALL;
      let mut subscriptions = vec![
         events::listen_first(Hook::Arriving, Event::MessageCreate, everywhere)?,
         events::listen_first(Hook::Arriving, Event::MessageUpdate, everywhere)?,
      ];
      for event in [
         Event::Ready,
         Event::GuildCreate,
         Event::ChannelCreate,
         Event::ChannelUpdate,
      ] {
         match events::listen(Hook::Channels, event, everywhere) {
            Ok(subscription) => subscriptions.push(subscription),
            Err(err) => {
               app::warn(&format!(
                  "blur-nsfw: no {} events: {}",
                  event.name(),
                  err.name()
               ))
            },
         }
      }
      let loading =
         |api: Endpoint| rest::hold_answers(Hook::Loading, &Route::to(api).only(Method::Get));
      let editing = rest::hold_requests(
         Hook::Editing,
         &Route::to(Endpoint::Message).only(Method::Patch),
      );
      STATE.with_borrow_mut(|state| {
         state.subscriptions = subscriptions;
         state.interceptors = vec![
            loading(Endpoint::Messages),
            loading(Endpoint::Pins),
            loading(Endpoint::Search),
            editing,
         ];
      });
      load_restricted_channels().await;
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let channels = payload.channels();
      STATE.with_borrow_mut(|state| {
         for channel in &channels {
            let Some(id) = channel.id("id") else {
               continue;
            };
            if channel.truth("nsfw").unwrap_or(false) {
               state.restricted.insert(id);
            } else {
               state.restricted.remove(&id);
            }
         }
      });
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      if let Some(message) = payload.message() {
         cover_and_log(&message, &Options::load());
      }
      true
   }

   async fn held(_tag: Hook, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if (200..300).contains(&status) {
         let options = Options::load();
         for message in body.messages() {
            cover_and_log(&message, &options);
         }
      }
      None
   }

   fn asked(_tag: Hook, request: Request, body: &Tree) -> Verdict {
      let parts = request
         .message
         .and_then(|id| STATE.with_borrow(|state| state.covered.get(&id).cloned()));
      let Some(parts) = parts else {
         return Verdict::Keep;
      };
      for message in body.messages() {
         let Some(typed) = message.content() else {
            continue;
         };
         let sent = cover::uncover(&typed, &parts);
         if sent != typed
            && let Err(err) = message.put_text("content", &sent)
         {
            app::warn(&format!(
               "blur-nsfw: an edit kept its spoiler marks: {}",
               err.name()
            ));
         }
      }
      Verdict::Keep
   }
}
