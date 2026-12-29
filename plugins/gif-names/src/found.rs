use velacord_sdk::{
   FromJson as _,
   Message,
   menus::Gif,
};

use crate::library::NamedGif;

#[derive(velacord_sdk::FromJson)]
struct Contents {
   content:     Option<String>,
   embeds:      Option<Vec<Embed>>,
   attachments: Option<Vec<Picture>>,
}

#[derive(velacord_sdk::FromJson)]
struct Embed {
   #[json(name = "type")]
   kind:      Option<String>,
   url:       Option<String>,
   image:     Option<Picture>,
   thumbnail: Option<Picture>,
}

#[derive(velacord_sdk::FromJson)]
struct Picture {
   url:    String,
   width:  Option<u32>,
   height: Option<u32>,
}

fn has_ending(link: &str, endings: &[&str]) -> bool {
   let page = link
      .split(['?', '#'])
      .next()
      .unwrap_or_default()
      .to_ascii_lowercase();
   endings.iter().any(|ending| page.ends_with(ending))
}

fn is_gif(link: &str) -> bool {
   has_ending(link, &[".gif"])
}

fn unnamed(url: String, preview: Option<Picture>) -> NamedGif {
   let (preview, width, height) = preview.map_or_else(
      || (String::new(), None, None),
      |picture| (picture.url, picture.width, picture.height),
   );
   NamedGif {
      name: String::new(),
      url,
      preview,
      width: width.unwrap_or_default(),
      height: height.unwrap_or_default(),
   }
}

fn in_embed(embed: Embed) -> Option<NamedGif> {
   if embed.kind.as_deref() == Some("gifv") {
      return Some(unnamed(embed.url?, embed.thumbnail.or(embed.image)));
   }
   let picture = [embed.image, embed.thumbnail]
      .into_iter()
      .flatten()
      .find(|picture| is_gif(&picture.url))?;
   let link = embed
      .url
      .filter(|link| is_gif(link))
      .unwrap_or_else(|| picture.url.clone());
   Some(unnamed(link, Some(picture)))
}

fn in_text(text: &str) -> Option<NamedGif> {
   let link = text
      .split(|letter: char| letter.is_whitespace() || matches!(letter, '<' | '>' | '(' | ')' | '|'))
      .find(|word| word.starts_with("http") && is_gif(word))?;
   Some(NamedGif {
      preview: link.to_owned(),
      ..unnamed(link.to_owned(), None)
   })
}

fn in_part(part: &Message) -> Option<NamedGif> {
   let contents = Contents::from_tree(part)?;
   let embeds = contents.embeds.unwrap_or_default();
   let files = contents.attachments.unwrap_or_default();
   embeds
      .into_iter()
      .find_map(in_embed)
      .or_else(|| {
         files
            .into_iter()
            .find(|file| is_gif(&file.url))
            .map(|file| unnamed(file.url.clone(), Some(file)))
      })
      .or_else(|| in_text(&contents.content?))
}

pub fn in_message(message: &Message) -> Option<NamedGif> {
   in_part(message).or_else(|| {
      message
         .list("message_snapshots/*/message")
         .iter()
         .find_map(in_part)
   })
}

pub fn in_picker(gif: Gif) -> NamedGif {
   let preview = gif
      .src
      .filter(|src| !has_ending(src, &[".mp4", ".webm"]))
      .or_else(|| is_gif(&gif.url).then(|| gif.url.clone()))
      .unwrap_or_default();
   NamedGif {
      name: String::new(),
      url: gif.url,
      preview,
      width: gif.width,
      height: gif.height,
   }
}
