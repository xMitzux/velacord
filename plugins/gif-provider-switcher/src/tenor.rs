use std::collections::BTreeMap;

use crate::{
   gif::{
      Ask,
      Category,
      Collected,
      Gif,
   },
   web::{
      MOST_PAGES,
      PAGE_SIZE,
      note_missing_page,
      read,
   },
};

const SERVICE: &str = "https://api.tenor.com/v1";
const KEY: &str = "3Z0688EVWYKH";
const SUGGESTIONS: &str = "5";

#[derive(velacord_sdk::FromJson)]
struct Page {
   results: Vec<Entry>,
   next:    Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct Entry {
   id:       String,
   title:    Option<String>,
   h1_title: Option<String>,
   itemurl:  String,
   media:    Vec<BTreeMap<String, File>>,
}

#[derive(Clone, velacord_sdk::FromJson)]
struct File {
   url:     String,
   dims:    Option<Vec<u32>>,
   preview: Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct Suggestions {
   results: Vec<String>,
}

#[derive(velacord_sdk::FromJson)]
struct Categories {
   tags: Vec<Tag>,
}

#[derive(velacord_sdk::FromJson)]
struct Tag {
   searchterm: String,
   image:      String,
}

fn language(locale: &str) -> String {
   locale.to_ascii_lowercase().replace('-', "_")
}

fn gif_from(entry: Entry, format: &str) -> Option<Gif> {
   let files = entry.media.into_iter().next()?;
   let moving = files.get("gif");
   let shown = files.get(format).or_else(|| files.get("mp4")).or(moving)?;
   let size = shown.dims.as_deref().unwrap_or_default();
   let title = [entry.title, entry.h1_title]
      .into_iter()
      .flatten()
      .find(|title| !title.is_empty())
      .unwrap_or_default();
   let preview = [moving, Some(shown)]
      .into_iter()
      .flatten()
      .filter_map(|file| file.preview.clone())
      .find(|preview| !preview.is_empty())
      .unwrap_or_default();
   Some(Gif {
      id: entry.id,
      title,
      url: entry.itemurl,
      src: shown.url.clone(),
      gif_src: moving.unwrap_or(shown).url.clone(),
      width: size.first().copied().unwrap_or_default(),
      height: size.get(1).copied().unwrap_or_default(),
      preview,
   })
}

async fn load(list: &str, ask: &Ask) -> Result<Vec<Gif>, String> {
   let language = language(&ask.locale);
   let address = format!("{SERVICE}/{list}");
   let page_size = ask.limit.min(PAGE_SIZE).to_string();
   let mut found = Collected::up_to(ask.limit);
   let mut position = String::new();
   for _ in 0..MOST_PAGES {
      let mut parameters = vec![("key", KEY), ("locale", &language), ("limit", &page_size)];
      if !ask.words.is_empty() {
         parameters.push(("q", &ask.words));
      }
      if !position.is_empty() {
         parameters.push(("pos", &position));
      }
      let page = match read::<Page>(&address, &parameters).await {
         Ok(page) => page,
         Err(reason) if !found.is_empty() => {
            note_missing_page("Tenor", &reason);
            break;
         },
         Err(reason) => return Err(reason),
      };
      let is_last = page.results.is_empty();
      found.add(
         page
            .results
            .into_iter()
            .filter_map(|entry| gif_from(entry, &ask.format))
            .collect(),
      );
      position = page.next.unwrap_or_default();
      if is_last || found.is_full() || matches!(position.as_str(), "" | "0") {
         break;
      }
   }
   Ok(found.into_gifs())
}

pub async fn search(ask: &Ask) -> Result<Vec<Gif>, String> {
   load("search", ask).await
}

pub async fn trending(ask: &Ask) -> Result<Vec<Gif>, String> {
   load("trending", ask).await
}

pub async fn suggest(ask: &Ask) -> Result<Vec<String>, String> {
   let parameters = [
      ("key", KEY),
      ("locale", &language(&ask.locale)),
      ("limit", SUGGESTIONS),
      ("q", &ask.words),
   ];
   read::<Suggestions>(&format!("{SERVICE}/search_suggestions"), &parameters)
      .await
      .map(|answer| answer.results)
}

pub async fn categories(ask: &Ask) -> Result<Vec<Category>, String> {
   let parameters = [
      ("key", KEY),
      ("locale", &language(&ask.locale)),
      ("type", "featured"),
   ];
   let answer = read::<Categories>(&format!("{SERVICE}/categories"), &parameters).await?;
   Ok(answer
      .tags
      .into_iter()
      .map(|tag| {
         Category {
            name: tag.searchterm,
            src:  tag.image,
         }
      })
      .collect())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn writes_the_language_like_tenor_does() {
      assert_eq!(language("en-US"), "en_us");
      assert_eq!(language("de"), "de");
   }
}
