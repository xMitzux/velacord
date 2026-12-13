#![allow(dead_code)]

use crate::{
   clock,
   history::{
      author_name,
      message_id,
      text_of,
   },
   velacord::plugin::json::Value,
};

const VOICE_MESSAGE_FLAG: u64 = 1 << 13;
const SPOILER_FLAG: u64 = 1 << 3;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sort {
   Picture,
   Gif,
   Video,
   Voice,
   Audio,
   File,
}

impl Sort {
   pub const fn label(self) -> &'static str {
      match self {
         Self::Picture => "Picture",
         Self::Gif => "GIF",
         Self::Video => "Video",
         Self::Voice => "Voice message",
         Self::Audio => "Audio",
         Self::File => "File",
      }
   }

   pub const fn plural(self) -> &'static str {
      match self {
         Self::Picture => "Pictures",
         Self::Gif => "GIFs",
         Self::Video => "Videos",
         Self::Voice => "Voice messages",
         Self::Audio => "Audio files",
         Self::File => "Other files",
      }
   }

   pub const fn visual(self) -> bool {
      matches!(self, Self::Picture | Self::Gif)
   }
}

#[derive(Clone)]
pub struct Item {
   pub sort:     Sort,
   pub url:      String,
   pub preview:  Option<String>,
   pub name:     String,
   pub size:     u64,
   pub width:    u32,
   pub height:   u32,
   pub embedded: bool,
   pub spoiler:  bool,
   pub message:  u64,
   pub author:   String,
   pub at:       u64,
}

fn number(value: &Value, key: &str) -> u64 {
   value.get(key).and_then(|number| number.unsigned()).unwrap_or(0)
}

fn side(value: &Value, key: &str) -> u32 {
   u32::try_from(number(value, key)).unwrap_or(0)
}

fn extension(name: &str) -> String {
   name
      .rsplit_once('.')
      .map(|(_, ext)| ext.to_ascii_lowercase())
      .unwrap_or_default()
}

fn sort_of(content_type: &str, name: &str, voice: bool) -> Sort {
   let ext = extension(name.split('?').next().unwrap_or(name));
   if voice {
      return Sort::Voice;
   }
   if content_type == "image/gif" || ext == "gif" {
      return Sort::Gif;
   }
   if content_type.starts_with("image/") || matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "avif" | "bmp") {
      return Sort::Picture;
   }
   if content_type.starts_with("video/") || matches!(ext.as_str(), "mp4" | "webm" | "mov" | "mkv" | "m4v") {
      return Sort::Video;
   }
   if content_type.starts_with("audio/") || matches!(ext.as_str(), "mp3" | "ogg" | "wav" | "flac" | "m4a" | "opus") {
      return Sort::Audio;
   }
   Sort::File
}

fn site_name(url: &str) -> String {
   url
      .split_once("://")
      .map_or(url, |(_, rest)| rest)
      .split(['/', '?', '#'])
      .next()
      .unwrap_or("")
      .trim_start_matches("www.")
      .to_owned()
}

pub fn items_in(message: &Value) -> Vec<Item> {
   let Some(id) = message_id(message) else {
      return Vec::new();
   };
   let author = author_name(message);
   let at = clock::snowflake_ms(id);
   let voice = number(message, "flags") & VOICE_MESSAGE_FLAG != 0;
   let mut found = Vec::new();
   for attachment in message.get("attachments").map(|list| list.items()).unwrap_or_default() {
      let Some(url) = text_of(&attachment, "url") else {
         continue;
      };
      let name = text_of(&attachment, "filename").unwrap_or_else(|| "file".to_owned());
      let content_type = text_of(&attachment, "content_type").unwrap_or_default();
      let sort = sort_of(&content_type, &name, voice);
      found.push(Item {
         sort,
         preview: text_of(&attachment, "proxy_url").or_else(|| Some(url.clone())),
         url,
         spoiler: name.starts_with("SPOILER_") || number(&attachment, "flags") & SPOILER_FLAG != 0,
         name,
         size: number(&attachment, "size"),
         width: side(&attachment, "width"),
         height: side(&attachment, "height"),
         embedded: false,
         message: id,
         author: author.clone(),
         at,
      });
   }
   for embed in message.get("embeds").map(|list| list.items()).unwrap_or_default() {
      let kind = text_of(&embed, "type").unwrap_or_default();
      let sort = match kind.as_str() {
         "image" => Sort::Picture,
         "gifv" => Sort::Gif,
         "video" => Sort::Video,
         _ => continue,
      };
      let picture = embed.get("thumbnail").or_else(|| embed.get("image"));
      let url = text_of(&embed, "url")
         .or_else(|| picture.as_ref().and_then(|picture| text_of(picture, "url")));
      let Some(url) = url else {
         continue;
      };
      let preview = picture
         .as_ref()
         .and_then(|picture| text_of(picture, "proxy_url").or_else(|| text_of(picture, "url")));
      let (width, height) = picture
         .as_ref()
         .map_or((0, 0), |picture| (side(picture, "width"), side(picture, "height")));
      found.push(Item {
         sort,
         name: text_of(&embed, "title").unwrap_or_else(|| site_name(&url)),
         url,
         preview,
         size: 0,
         width,
         height,
         embedded: true,
         spoiler: false,
         message: id,
         author: author.clone(),
         at,
      });
   }
   found
}

pub fn sized(preview: &str, width: u32, height: u32) -> String {
   if !preview.contains("media.discordapp.net") {
      return preview.to_owned();
   }
   let joiner = if preview.contains('?') { '&' } else { '?' };
   format!("{preview}{joiner}width={width}&height={height}")
}
