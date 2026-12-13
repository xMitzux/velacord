use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::HashSet,
};

use velacord::plugin::{
   audio::{
      AudioError,
      Voice,
      speak,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      now,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   ui::toast,
};
use velacord_sdk::Event;

const LONGEST_SPOKEN: usize = 180;
const MS_PER_CHAR: u64 = 75;
const PAUSE_MS: u64 = 1500;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Reading {
   #[default]
   #[choice(value = "short", label = "Only who said the keyword and where")]
   Short,
   #[choice(value = "whole", label = "The whole message")]
   Whole,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "keywords",
      title = "Keywords",
      description = "Separate them with commas, for example: raid, giveaway, your name. Whole words only, upper and lower case do not matter",
      default = ""
   )]
   keywords:  String,
   #[setting(
      key = "servers",
      title = "Only in these servers",
      description = "Leave empty to listen in every server",
      default = "",
      ids = "servers"
   )]
   servers:   String,
   #[setting(key = "dms", title = "Also in direct messages", default = true)]
   dms:       bool,
   #[setting(key = "reading", title = "What to read out", default = Reading::Short)]
   reading:   Reading,
   #[setting(key = "skipBots", title = "Skip bots", default = true)]
   skip_bots: bool,
   #[setting(
      key = "volume",
      title = "Voice volume",
      description = "From 0 to 100",
      default = 80.0
   )]
   volume:    f64,
   #[setting(
      key = "speed",
      title = "Speaking speed",
      description = "From -10 (slow) to 10 (fast)",
      default = 0.0
   )]
   speed:     f64,
}

struct Prepared {
   options:  Options,
   keywords: Vec<String>,
   servers:  HashSet<u64>,
}

impl Prepared {
   fn from(options: Options) -> Self {
      Self {
         keywords: keywords_in(&options.keywords),
         servers: ids_in(&options.servers),
         options,
      }
   }
}

thread_local! {
   static PREPARED: RefCell<Option<Prepared>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
   static BUSY_UNTIL: Flag<u64> = const { Flag::new(0) };
   static WARNED: Flag<bool> = const { Flag::new(false) };
}

fn keywords_in(text: &str) -> Vec<String> {
   let mut seen = HashSet::new();
   text
      .split(',')
      .map(|word| word.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase())
      .filter(|word| !word.is_empty() && seen.insert(word.clone()))
      .collect()
}

fn ids_in(text: &str) -> HashSet<u64> {
   text
      .split(|c: char| c == ',' || c.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}

fn is_word_char(c: char) -> bool {
   c.is_alphanumeric() || c == '_'
}

fn found_keyword(content: &str, keywords: &[String]) -> Option<String> {
   let lowered = content.to_lowercase();
   keywords
      .iter()
      .find(|keyword| {
         lowered.match_indices(keyword.as_str()).any(|(start, matched)| {
            let before = lowered[..start].chars().next_back();
            let after = lowered[start + matched.len()..].chars().next();
            !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
         })
      })
      .cloned()
}

fn spoken_word(word: &str) -> String {
   if word.starts_with("http://") || word.starts_with("https://") {
      return "a link".to_owned();
   }
   if let Some(inner) = word.strip_prefix('<').and_then(|rest| rest.strip_suffix('>')) {
      if inner.starts_with("@&") {
         return "a role".to_owned();
      }
      if inner.starts_with('@') {
         return "someone".to_owned();
      }
      if inner.starts_with('#') {
         return "a channel".to_owned();
      }
      let mut parts = inner.split(':');
      if matches!(parts.next(), Some("" | "a"))
         && let Some(name) = parts.next()
      {
         return name.replace('_', " ");
      }
   }
   word.chars().filter(|c| !matches!(c, '*' | '_' | '~' | '`' | '|')).collect()
}

fn spoken_text(content: &str) -> String {
   let words = content
      .split_whitespace()
      .map(spoken_word)
      .filter(|word| !word.is_empty())
      .collect::<Vec<_>>()
      .join(" ");
   if words.chars().count() <= LONGEST_SPOKEN {
      return words;
   }
   let cut = words.chars().take(LONGEST_SPOKEN).collect::<String>();
   let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
   format!("{cut}, and more")
}

fn text_of(value: Option<Value>) -> Option<String> {
   value?.text().filter(|text| !text.trim().is_empty())
}

fn author_name(json: &Value) -> String {
   let author = json.get("author");
   text_of(json.get("member").and_then(|member| member.get("nick")))
      .or_else(|| text_of(author.as_ref().and_then(|author| author.get("global_name"))))
      .or_else(|| text_of(author.as_ref().and_then(|author| author.get("username"))))
      .unwrap_or_else(|| "Someone".to_owned())
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
   .filter(|text| !text.trim().is_empty())
}

async fn channel_name(channel: u64) -> Option<String> {
   let rows = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1"
         .to_owned(),
      vec![format!("%:{channel:020}")],
   )
   .await
   .inspect_err(|err| write(Level::Debug, &format!("keyword-speaker: channel name: {err}")))
   .ok()?;
   cell_text(rows.rows.first()?.first()).map(|name| name.replace(['-', '_'], " "))
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 0..=100 first"
)]
fn volume(options: &Options) -> u8 {
   if options.volume.is_finite() {
      options.volume.clamp(0.0, 100.0).round() as u8
   } else {
      80
   }
}

#[expect(clippy::cast_possible_truncation, reason = "clamped to -10..=10 first")]
fn rate(options: &Options) -> i8 {
   if options.speed.is_finite() {
      options.speed.clamp(-10.0, 10.0).round() as i8
   } else {
      0
   }
}

fn should_listen(prepared: &Prepared, guild: Option<u64>, is_bot: bool) -> bool {
   if prepared.keywords.is_empty() || (is_bot && prepared.options.skip_bots) {
      return false;
   }
   match guild {
      Some(guild) => prepared.servers.is_empty() || prepared.servers.contains(&guild),
      None => prepared.options.dms,
   }
}

async fn say(text: &str, options: &Options) {
   let at = now();
   if at < BUSY_UNTIL.get() {
      return;
   }
   let length = u64::try_from(text.chars().count()).unwrap_or(u64::MAX);
   BUSY_UNTIL.set(at.saturating_add(length.saturating_mul(MS_PER_CHAR)).saturating_add(PAUSE_MS));
   let voice = Voice {
      volume: volume(options),
      rate:   rate(options),
   };
   match speak(text.to_owned(), voice).await {
      Ok(()) | Err(AudioError::Busy) => {},
      Err(err) => {
         write(Level::Warn, &format!("keyword-speaker: speak: {}", err.name()));
         if !WARNED.replace(true) {
            toast("Keyword Speaker can't speak on this computer");
         }
      },
   }
}

async fn message(payload: &Payload) {
   let Some(author) = payload.author() else {
      return;
   };
   if Some(author) == current_user() || now() < BUSY_UNTIL.get() {
      return;
   }
   let Some(content) = payload.content().filter(|content| !content.trim().is_empty()) else {
      return;
   };
   let json = payload.json();
   let is_bot = json
      .get("author")
      .and_then(|author| author.get("bot"))
      .and_then(|bot| bot.boolean())
      == Some(true);
   let guild = payload.guild();
   let Some((keyword, options)) = PREPARED.with_borrow_mut(|cached| {
      let prepared = cached.get_or_insert_with(|| Prepared::from(Options::load()));
      if !should_listen(prepared, guild, is_bot) {
         return None;
      }
      Some((found_keyword(&content, &prepared.keywords)?, prepared.options.clone()))
   }) else {
      return;
   };
   let name = author_name(&json);
   let text = match options.reading {
      Reading::Whole => format!("{name} says: {}", spoken_text(&content)),
      Reading::Short => {
         let place = match (guild, payload.channel()) {
            (Some(_), Some(channel)) => {
               channel_name(channel)
                  .await
                  .map_or_else(|| "a server channel".to_owned(), |name| format!("channel {name}"))
            },
            _ => "a direct message".to_owned(),
         };
         format!("{name} said {keyword} in {place}")
      },
   };
   say(&text, &options).await;
}

struct KeywordSpeaker;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, audio],
   settings: Options,
   description: "Reads messages aloud when they contain one of your keywords",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for KeywordSpeaker {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hook = subscribe(Hook::Message.into(), Event::MessageCreate.name(), all)
         .map_err(|err| format!("messages are not available: {}", err.name()))?;
      HOOKS.set(vec![hook]);
      Ok(())
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      message(payload).await;
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      PREPARED.set(Some(Prepared::from(options)));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn keywords_match_whole_words_only() {
      let keywords = keywords_in("Raid, game  night, ,raid");
      assert_eq!(keywords, vec!["raid".to_owned(), "game night".to_owned()]);
      assert_eq!(found_keyword("RAID now!", &keywords), Some("raid".to_owned()));
      assert_eq!(found_keyword("we are raiding", &keywords), None);
      assert_eq!(found_keyword("Game night at 8", &keywords), Some("game night".to_owned()));
      assert_eq!(found_keyword("endgame nights", &keywords), None);
   }

   #[test]
   fn spoken_text_drops_noise_and_stays_short() {
      assert_eq!(
         spoken_text("hey <@123> look **here** https://x.y <:pog_champ:9>"),
         "hey someone look here a link pog champ"
      );
      let long = "word ".repeat(100);
      assert!(spoken_text(&long).chars().count() < LONGEST_SPOKEN + 20);
   }
}
