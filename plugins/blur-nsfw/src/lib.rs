mod cover;

use std::collections::HashSet;

use velacord_sdk::{
   Hold,
   Message,
   Tree,
   Trouble,
   Verdict,
   app,
   data::file_mark,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   past,
   recent::Recent,
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
   },
   stay,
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

velacord_sdk::options! {
   blur_images = switch(on),
      "Blur images",
      "Cover pictures and the preview pictures of links in age-restricted channels until you click them";

   blur_videos = switch(on),
      "Blur videos",
      "Cover videos and links with a video preview in age-restricted channels until you click them";

   blur_gifs = switch(on),
      "Blur GIFs",
      "Cover GIF files and GIFs from the GIF picker in age-restricted channels until you click them";

   ignore_own_messages = switch(off),
      "Leave your own messages as they are",
      "What you post yourself stays visible for you";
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

struct State {
   restricted: HashSet<u64>,
   covered:    Recent<Vec<String>>,
}

impl Default for State {
   fn default() -> Self {
      Self {
         restricted: HashSet::new(),
         covered:    Recent::at_least(MOST_EDITABLE),
      }
   }
}

velacord_sdk::memory! {
   STATE: State;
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
      STATE.with_borrow_mut(|state| state.covered.keep(id, parts));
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

async fn load_restricted_channels() {
   match past::ask(RESTRICTED_CHANNELS.to_owned(), Vec::new()).await {
      Ok(found) => {
         let ids = found
            .rows
            .iter()
            .filter_map(|row| row.first()?.id())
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
   version: "0.3.4",
   author: "Velacord",
   enabled: false,
   tags: Hook,
   options: Options,
)]
impl Plugin for BlurNsfw {
   async fn start() -> Result<(), String> {
      let everywhere = Only::ALL;
      events::listen_first(Hook::Arriving, Event::MessageCreate, everywhere).hold()?;
      events::listen_first(Hook::Arriving, Event::MessageUpdate, everywhere).hold()?;
      events::watch([
         (Hook::Channels, Event::Ready),
         (Hook::Channels, Event::GuildCreate),
         (Hook::Channels, Event::ChannelCreate),
         (Hook::Channels, Event::ChannelUpdate),
      ]);
      let loading =
         |api: Endpoint| rest::hold_answers(Hook::Loading, &Route::to(api).only(Method::Get));
      stay([Endpoint::Messages, Endpoint::Pins, Endpoint::Search].map(loading));
      stay(rest::hold_requests(
         Hook::Editing,
         &Route::to(Endpoint::Message).only(Method::Patch),
      ));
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
         .and_then(|id| STATE.with_borrow(|state| state.covered.get(id).cloned()));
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
