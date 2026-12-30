use velacord_sdk::{
   Tree,
   names,
};

const VOICE_MESSAGE_FLAG: u64 = 1 << 13;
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
}

#[derive(Clone)]
pub struct Item {
   pub sort:     Sort,
   pub name:     String,
   pub size:     u64,
   pub embedded: bool,
   pub author:   String,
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
   if content_type.starts_with("image/")
      || matches!(
         ext.as_str(),
         "png" | "jpg" | "jpeg" | "webp" | "avif" | "bmp"
      )
   {
      return Sort::Picture;
   }
   if content_type.starts_with("video/")
      || matches!(ext.as_str(), "mp4" | "webm" | "mov" | "mkv" | "m4v")
   {
      return Sort::Video;
   }
   if content_type.starts_with("audio/")
      || matches!(
         ext.as_str(),
         "mp3" | "ogg" | "wav" | "flac" | "m4a" | "opus"
      )
   {
      return Sort::Audio;
   }
   Sort::File
}

fn site_name(url: &str) -> String {
   url.split_once("://")
      .map_or(url, |(_, rest)| rest)
      .split(['/', '?', '#'])
      .next()
      .unwrap_or("")
      .trim_start_matches("www.")
      .to_owned()
}

pub fn items_in(message: &Tree) -> Vec<Item> {
   if message.id("id").is_none() {
      return Vec::new();
   }
   let author = names::author(message);
   let voice = message.id("flags").unwrap_or(0) & VOICE_MESSAGE_FLAG != 0;
   let mut found = Vec::new();
   for attachment in message.list("attachments") {
      if attachment.word("url").is_none() {
         continue;
      }
      let name = attachment
         .word("filename")
         .unwrap_or_else(|| "file".to_owned());
      let content_type = attachment.word("content_type").unwrap_or_default();
      let sort = sort_of(&content_type, &name, voice);
      found.push(Item {
         sort,
         name,
         size: attachment.id("size").unwrap_or(0),
         embedded: false,
         author: author.clone(),
      });
   }
   for embed in message.list("embeds") {
      let kind = embed.word("type").unwrap_or_default();
      let sort = match kind.as_str() {
         "image" => Sort::Picture,
         "gifv" => Sort::Gif,
         "video" => Sort::Video,
         _ => continue,
      };
      let picture = embed.at("thumbnail").or_else(|| embed.at("image"));
      let url = embed
         .word("url")
         .or_else(|| picture.as_ref().and_then(|picture| picture.word("url")));
      let Some(url) = url else {
         continue;
      };
      found.push(Item {
         sort,
         name: embed.word("title").unwrap_or_else(|| site_name(&url)),
         size: 0,
         embedded: true,
         author: author.clone(),
      });
   }
   found
}
