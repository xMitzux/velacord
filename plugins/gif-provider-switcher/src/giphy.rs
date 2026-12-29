use velacord_sdk::FromJson;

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

const SERVICE: &str = "https://api.giphy.com/v1";
const KEY: &str = "Gc7131jiJuvI7IdN0HZ1D7nh0ow5BU6g";
const SUGGESTIONS: &str = "5";
const WHOLE_LOCALES: [&str; 2] = ["zh-CN", "zh-TW"];

#[derive(velacord_sdk::FromJson)]
struct Answer<T: FromJson> {
   data: Vec<T>,
}

#[derive(velacord_sdk::FromJson)]
struct Entry {
   id:     String,
   title:  Option<String>,
   url:    String,
   images: Images,
}

#[derive(velacord_sdk::FromJson)]
struct Images {
   original:           Option<File>,
   fixed_height:       File,
   fixed_height_still: Option<File>,
}

#[derive(velacord_sdk::FromJson)]
struct File {
   url:    String,
   mp4:    Option<String>,
   webp:   Option<String>,
   width:  Option<String>,
   height: Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct Suggestion {
   name: String,
}

#[derive(velacord_sdk::FromJson)]
struct Topic {
   name: String,
   gif:  TopicPicture,
}

#[derive(velacord_sdk::FromJson)]
struct TopicPicture {
   images: Images,
}

fn language(locale: &str) -> &str {
   if WHOLE_LOCALES.contains(&locale) {
      return locale;
   }
   locale.split(['-', '_']).next().unwrap_or(locale)
}

fn pixels(text: Option<&String>) -> u32 {
   text
      .and_then(|digits| digits.parse().ok())
      .unwrap_or_default()
}

fn gif_from(entry: Entry, format: &str) -> Gif {
   let shown = entry.images.fixed_height;
   let width = pixels(shown.width.as_ref());
   let height = pixels(shown.height.as_ref());
   let wanted = if format.contains("webp") {
      shown.webp
   } else if format.contains("gif") {
      None
   } else {
      shown.mp4
   };
   let src = wanted
      .filter(|address| !address.is_empty())
      .unwrap_or_else(|| shown.url.clone());
   Gif {
      id: entry.id,
      title: entry.title.unwrap_or_default(),
      url: entry.url,
      src,
      gif_src: entry
         .images
         .original
         .map_or(shown.url, |original| original.url),
      width,
      height,
      preview: entry
         .images
         .fixed_height_still
         .map(|still| still.url)
         .unwrap_or_default(),
   }
}

async fn load(list: &str, ask: &Ask) -> Result<Vec<Gif>, String> {
   let address = format!("{SERVICE}/gifs/{list}");
   let page_size = ask.limit.min(PAGE_SIZE).to_string();
   let mut found = Collected::up_to(ask.limit);
   let mut skipped = 0;
   for _ in 0..MOST_PAGES {
      let offset = skipped.to_string();
      let mut parameters = vec![
         ("api_key", KEY),
         ("lang", language(&ask.locale)),
         ("limit", &page_size),
         ("offset", &offset),
      ];
      if !ask.words.is_empty() {
         parameters.push(("q", &ask.words));
      }
      let page = match read::<Answer<Entry>>(&address, &parameters).await {
         Ok(answer) => answer.data,
         Err(reason) if !found.is_empty() => {
            note_missing_page("Giphy", &reason);
            break;
         },
         Err(reason) => return Err(reason),
      };
      let is_last = page.is_empty();
      skipped += page.len();
      found.add(
         page
            .into_iter()
            .map(|entry| gif_from(entry, &ask.format))
            .collect(),
      );
      if is_last || found.is_full() {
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
      ("api_key", KEY),
      ("lang", language(&ask.locale)),
      ("limit", SUGGESTIONS),
      ("q", &ask.words),
   ];
   let answer =
      read::<Answer<Suggestion>>(&format!("{SERVICE}/gifs/search/tags"), &parameters).await?;
   Ok(answer
      .data
      .into_iter()
      .map(|suggestion| suggestion.name)
      .collect())
}

pub async fn categories(ask: &Ask) -> Result<Vec<Category>, String> {
   let parameters = [("api_key", KEY), ("lang", language(&ask.locale))];
   let answer = read::<Answer<Topic>>(&format!("{SERVICE}/gifs/categories"), &parameters).await?;
   Ok(answer
      .data
      .into_iter()
      .map(|topic| {
         Category {
            name: topic.name,
            src:  topic.gif.images.fixed_height.url,
         }
      })
      .collect())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn keeps_only_the_language_except_for_chinese() {
      assert_eq!(language("en-US"), "en");
      assert_eq!(language("zh-TW"), "zh-TW");
      assert_eq!(language("de"), "de");
   }
}
