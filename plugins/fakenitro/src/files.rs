use std::{
   cell::RefCell,
   collections::HashMap,
};

use crate::{
   ToJson as _,
   velacord::plugin::{
      commands::Suggestion,
      discord::get,
      discord_write::{
         Write,
         WriteMethod,
         send,
      },
      host::now,
      http::{
         Method,
         Request,
         fetch,
      },
      json::{
         Kind,
         Value,
      },
      log::{
         Level,
         write,
      },
      stores::{
         Cell,
         sql,
      },
      ui::toast,
   },
};

pub const MOST_FILES: usize = 10;
const MOST_BYTES: usize = 8 << 20;
const MOST_WAITING: usize = 20;
const MOST_SUGGESTIONS: usize = 25;
const SOUNDS_FRESH_MS: u64 = 5 * 60 * 1000;
pub const GAP: char = '\u{E000}';

#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
   pub url:  String,
   pub name: String,
}

pub struct Job {
   pub channel:  u64,
   pub json:     String,
   pub text:     String,
   pub linked:   String,
   pub pictures: Vec<Picture>,
}

struct Sent {
   name:     String,
   uploaded: String,
}

#[derive(Clone)]
pub struct Sound {
   id:   u64,
   name: String,
}

#[derive(Default)]
struct Outbox {
   jobs: HashMap<u64, Job>,
   last: u64,
}

thread_local! {
   static OUTBOX: RefCell<Outbox> = RefCell::new(Outbox::default());
   static SOUNDS: RefCell<HashMap<u64, (u64, Vec<Sound>)>> = RefCell::new(HashMap::new());
}

pub fn close_gaps(text: &str) -> String {
   let mut out = String::with_capacity(text.len());
   let mut rest = text.chars().peekable();
   while let Some(character) = rest.next() {
      if character != GAP {
         out.push(character);
         continue;
      }
      let open = out.chars().next_back().is_none_or(char::is_whitespace);
      if open && rest.peek() == Some(&' ') {
         rest.next();
      }
   }
   out.trim().to_owned()
}

pub fn safe_name(name: &str) -> String {
   let cleaned = name
      .chars()
      .map(|character| {
         if character.is_alphanumeric() || matches!(character, '_' | '-') {
            character
         } else {
            '_'
         }
      })
      .take(60)
      .collect::<String>();
   if cleaned.trim_matches('_').is_empty() {
      "file".to_owned()
   } else {
      cleaned
   }
}

pub fn queue(job: Job) -> Option<u64> {
   OUTBOX.with_borrow_mut(|outbox| {
      if outbox.jobs.len() >= MOST_WAITING {
         return None;
      }
      outbox.last += 1;
      let id = outbox.last;
      outbox.jobs.insert(id, job);
      Some(id)
   })
}

async fn load(url: &str) -> Result<(Vec<u8>, Option<String>), String> {
   let response = fetch(Request {
      method:  Method::Get,
      url:     url.to_owned(),
      headers: Vec::new(),
      body:    None,
   })
   .await
   .map_err(|err| format!("loading it failed ({err:?})"))?;
   if !(200..300).contains(&response.status) || response.body.is_empty() {
      return Err(format!("loading it failed (error {})", response.status));
   }
   if response.body.len() > MOST_BYTES {
      return Err("it's too big".to_owned());
   }
   let kind = response
      .headers
      .into_iter()
      .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
      .map(|(_, kind)| kind);
   Ok((response.body, kind))
}

async fn post(path: String, body: String) -> Result<String, String> {
   let request = Write {
      method: WriteMethod::Post,
      path,
      body: Some(body),
   };
   match send(request).await {
      Ok(response) if (200..300).contains(&response.status) => Ok(response.body),
      Ok(response) => Err(format!("Discord answered {}", response.status)),
      Err(err) => Err(format!("Discord couldn't be reached ({})", err.name())),
   }
}

async fn store(channel: u64, name: &str, kind: &str, bytes: Vec<u8>) -> Result<Sent, String> {
   let ask = format!(
      "{{\"files\":[{{\"filename\":{},\"file_size\":{},\"id\":\"0\",\"is_clip\":false}}]}}",
      name.to_owned().to_json(),
      bytes.len()
   );
   let answer = post(format!("/channels/{channel}/attachments"), ask).await?;
   let spot = Value::parse(&answer)
      .and_then(|answer| answer.get("attachments")?.items().into_iter().next())
      .ok_or("Discord gave no upload spot")?;
   let part = |key: &str| {
      spot
         .get(key)
         .and_then(|text| text.text())
         .ok_or("Discord gave no upload spot")
   };
   let uploaded = part("upload_filename")?;
   let put = fetch(Request {
      method:  Method::Put,
      url:     part("upload_url")?,
      headers: vec![("Content-Type".to_owned(), kind.to_owned())],
      body:    Some(bytes),
   })
   .await
   .map_err(|err| format!("the upload failed ({err:?})"))?;
   if !(200..300).contains(&put.status) {
      return Err(format!("the upload failed (error {})", put.status));
   }
   Ok(Sent {
      name: name.to_owned(),
      uploaded,
   })
}

async fn store_all(channel: u64, pictures: &[Picture]) -> Result<Vec<Sent>, String> {
   let mut files = Vec::with_capacity(pictures.len());
   for picture in pictures {
      let (bytes, kind) = load(&picture.url).await?;
      let kind = kind.unwrap_or_else(|| "application/octet-stream".to_owned());
      files.push(store(channel, &picture.name, &kind, bytes).await?);
   }
   Ok(files)
}

fn listed(first: usize, files: &[Sent]) -> Vec<String> {
   (first..)
      .zip(files)
      .map(|(id, file)| {
         format!(
            "{{\"id\":\"{id}\",\"filename\":{},\"uploaded_filename\":{}}}",
            file.name.to_json(),
            file.uploaded.to_json()
         )
      })
      .collect()
}

fn with_text(json: &str, text: &str, files: &[Sent]) -> Option<String> {
   let message = Value::parse(json)?;
   message.set("content", &text.to_owned().to_json());
   if !files.is_empty() {
      let there = message
         .get("attachments")
         .filter(|list| list.kind() == Kind::Array)
         .map(|list| list.items())
         .unwrap_or_default();
      let list = there
         .iter()
         .map(Value::to_text)
         .chain(listed(there.len(), files))
         .collect::<Vec<_>>();
      message.set("attachments", &format!("[{}]", list.join(",")));
   }
   Some(message.to_text())
}

pub async fn send_queued(id: u64) {
   let Some(job) = OUTBOX.with_borrow_mut(|outbox| outbox.jobs.remove(&id)) else {
      return;
   };
   let files = store_all(job.channel, &job.pictures).await.unwrap_or_else(|why| {
      write(Level::Info, &format!("sending a link instead of a file: {why}"));
      Vec::new()
   });
   let text = if files.is_empty() { &job.linked } else { &job.text };
   let path = format!("/channels/{}/messages", job.channel);
   let sent = match with_text(&job.json, text, &files) {
      Some(body) => post(path, body).await,
      None => Err("the message couldn't be read".to_owned()),
   };
   if let Err(why) = sent {
      toast(&format!("Couldn't send your message: {why}"));
   }
}

pub async fn send_one(channel: u64, picture: Picture) -> Result<(), String> {
   let files = store_all(channel, &[picture]).await?;
   let body = format!(
      "{{\"content\":\"\",\"attachments\":[{}]}}",
      listed(0, &files).join(",")
   );
   post(format!("/channels/{channel}/messages"), body)
      .await
      .map(|_| ())
}

fn sounds_in(body: &str) -> Vec<Sound> {
   let Some(body) = Value::parse(body) else {
      return Vec::new();
   };
   body
      .get("items")
      .unwrap_or(body)
      .items()
      .into_iter()
      .filter_map(|sound| {
         let id = sound.get("sound_id")?;
         let id = id
            .unsigned()
            .or_else(|| id.text().and_then(|text| text.parse().ok()))?;
         Some(Sound {
            id,
            name: sound.get("name")?.text()?,
         })
      })
      .collect()
}

async fn sounds_at(place: u64, path: String) -> Vec<Sound> {
   let at = now();
   let known = SOUNDS.with_borrow(|sounds| {
      sounds
         .get(&place)
         .filter(|(loaded, _)| at.saturating_sub(*loaded) < SOUNDS_FRESH_MS)
         .map(|(_, list)| list.clone())
   });
   if let Some(known) = known {
      return known;
   }
   let Ok(response) = get(path).await else {
      return Vec::new();
   };
   if !(200..300).contains(&response.status) {
      return Vec::new();
   }
   let list = sounds_in(&response.body);
   SOUNDS.with_borrow_mut(|sounds| sounds.insert(place, (at, list.clone())));
   list
}

pub async fn sounds(guild: Option<u64>) -> Vec<Sound> {
   let mut list = Vec::new();
   if let Some(guild) = guild {
      list = sounds_at(guild, format!("/guilds/{guild}/soundboard-sounds")).await;
   }
   list.extend(sounds_at(0, "/soundboard-default-sounds".to_owned()).await);
   list
}

pub fn suggest(sounds: &[Sound], typed: &str) -> Vec<Suggestion> {
   let typed = typed.trim().to_lowercase();
   sounds
      .iter()
      .filter(|sound| sound.name.to_lowercase().contains(&typed))
      .take(MOST_SUGGESTIONS)
      .map(|sound| {
         Suggestion {
            label: sound.name.clone(),
            value: sound.id.to_string(),
         }
      })
      .collect()
}

pub fn pick<'a>(sounds: &'a [Sound], wanted: &str) -> Option<&'a Sound> {
   let wanted = wanted.trim();
   let id = wanted.parse::<u64>().ok();
   sounds
      .iter()
      .find(|sound| Some(sound.id) == id)
      .or_else(|| {
         sounds
            .iter()
            .find(|sound| sound.name.eq_ignore_ascii_case(wanted))
      })
}

pub async fn send_sound(channel: u64, sound: &Sound) -> Result<(), String> {
   let url = format!("https://cdn.discordapp.com/soundboard-sounds/{}", sound.id);
   let (bytes, _) = load(&url).await?;
   let (ending, kind) = if bytes.starts_with(b"OggS") {
      ("ogg", "audio/ogg")
   } else {
      ("mp3", "audio/mpeg")
   };
   let name = format!("{}.{ending}", safe_name(&sound.name));
   let file = store(channel, &name, kind, bytes).await?;
   let body = format!(
      "{{\"content\":\"\",\"attachments\":[{}]}}",
      listed(0, &[file]).join(",")
   );
   post(format!("/channels/{channel}/messages"), body)
      .await
      .map(|_| ())
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

pub async fn servers(typed: &str) -> Vec<Suggestion> {
   let query = "SELECT k, COALESCE(json_extract(CAST(v AS TEXT), '$.properties.name'), \
                json_extract(CAST(v AS TEXT), '$.name')) FROM guilds";
   let Ok(rows) = sql(query.to_owned(), Vec::new()).await else {
      return Vec::new();
   };
   let typed = typed.trim().to_lowercase();
   let mut found = rows
      .rows
      .iter()
      .filter_map(|row| {
         let id = cell_text(row.first())?
            .trim_start_matches('0')
            .parse::<u64>()
            .ok()?;
         let name = cell_text(row.get(1)).filter(|name| name.to_lowercase().contains(&typed))?;
         Some((name, id))
      })
      .collect::<Vec<_>>();
   found.sort_by_key(|(name, _)| name.to_lowercase());
   found
      .into_iter()
      .take(MOST_SUGGESTIONS)
      .map(|(label, id)| {
         Suggestion {
            label,
            value: id.to_string(),
         }
      })
      .collect()
}

#[cfg(test)]
mod tests {
   use super::{
      Sent,
      Sound,
      close_gaps,
      listed,
      pick,
      safe_name,
   };

   #[test]
   fn a_cut_emoji_leaves_no_double_space() {
      assert_eq!(close_gaps("hi \u{E000} there"), "hi there");
      assert_eq!(close_gaps("\u{E000}"), "");
      assert_eq!(close_gaps("\u{E000} hello"), "hello");
      assert_eq!(close_gaps("wow\u{E000}"), "wow");
      assert_eq!(close_gaps("a \u{E000} \u{E000} b"), "a b");
      assert_eq!(close_gaps("```\n    code\n``` \u{E000}"), "```\n    code\n```");
   }

   #[test]
   fn file_names_stay_simple() {
      assert_eq!(safe_name("Big Bruh!"), "Big_Bruh_");
      assert_eq!(safe_name("größe-1"), "größe-1");
      assert_eq!(safe_name("???"), "file");
   }

   #[test]
   fn new_files_come_after_the_ones_you_added() {
      let files = [Sent { name: "a\"b.png".to_owned(), uploaded: "x/y".to_owned() }];
      assert_eq!(listed(2, &files), vec![
         "{\"id\":\"2\",\"filename\":\"a\\\"b.png\",\"uploaded_filename\":\"x/y\"}".to_owned()
      ]);
   }

   #[test]
   fn a_sound_is_found_by_number_or_name() {
      let sounds = [
         Sound { id: 5, name: "Quack".to_owned() },
         Sound { id: 6, name: "Horn".to_owned() },
      ];
      assert_eq!(pick(&sounds, "6").map(|sound| sound.id), Some(6));
      assert_eq!(pick(&sounds, " quack ").map(|sound| sound.id), Some(5));
      assert!(pick(&sounds, "none").is_none());
   }
}
