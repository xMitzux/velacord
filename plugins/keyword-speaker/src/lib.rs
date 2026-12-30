use std::collections::HashSet;

use velacord_sdk::{
   Hold,
   Tree,
   Trouble,
   app,
   app::Level,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   past,
   screen,
   sound,
   sound::Speaker,
};

const LONGEST_SPOKEN: usize = 180;
const MS_PER_CHAR: u64 = 75;
const PAUSE_MS: u64 = 1500;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
}

velacord_sdk::options! {
   keywords = line,
      "Keywords",
      "Separate them with commas, for example: raid, giveaway, your name. Whole words only, upper and lower case do not matter";

   servers = servers,
      "Only in these servers",
      "Leave empty to listen in every server";

   dms = switch(on),
      "Also in direct messages";

   reading = one_of Reading {
      *Short "Only who said the keyword and where",
      Whole "The whole message",
   },
      "What to read out";

   skip_bots = switch(on),
      "Skip bots";

   volume = number(80.0),
      "Voice volume",
      "From 0 to 100";

   speed = number(0.0),
      "Speaking speed",
      "From -10 (slow) to 10 (fast)";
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

velacord_sdk::memory! {
   PREPARED: Option<Prepared>;
   BUSY_UNTIL: Cell<u64>;
   WARNED: Cell<bool>;
}

fn keywords_in(text: &str) -> Vec<String> {
   let mut seen = HashSet::new();
   text
      .split(',')
      .map(|word| {
         word
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
      })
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
         lowered
            .match_indices(keyword.as_str())
            .any(|(start, matched)| {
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
   if let Some(inner) = word
      .strip_prefix('<')
      .and_then(|rest| rest.strip_suffix('>'))
   {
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
   word
      .chars()
      .filter(|c| !matches!(c, '*' | '_' | '~' | '`' | '|'))
      .collect()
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

fn name_of_author(json: &Tree) -> String {
   let author = json.at("author");
   json
      .at("member")
      .and_then(|member| member.at("nick"))
      .and_then(|value| value.word(""))
      .or_else(|| {
         author
            .as_ref()
            .and_then(|author| author.at("global_name"))
            .and_then(|value| value.word(""))
      })
      .or_else(|| {
         author
            .as_ref()
            .and_then(|author| author.at("username"))
            .and_then(|value| value.word(""))
      })
      .unwrap_or_else(|| "Someone".to_owned())
}

async fn name_of_channel(channel: u64) -> Option<String> {
   let rows = past::ask(
      "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1"
         .to_owned(),
      vec![format!("%:{channel:020}")],
   )
   .await
   .inspect_err(|err| {
      app::log(
         Level::Debug,
         &format!("keyword-speaker: channel name: {err}"),
      )
   })
   .ok()?;
   rows
      .rows
      .first()?
      .text(0)
      .map(|name| name.replace(['-', '_'], " "))
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "it stays between 0 and 100"
)]
fn volume(options: &Options) -> u8 {
   if options.volume.is_finite() {
      options.volume.clamp(0.0, 100.0).round() as u8
   } else {
      80
   }
}

#[expect(
   clippy::cast_possible_truncation,
   reason = "it stays between -10 and 10"
)]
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
   let at = app::clock();
   if at < BUSY_UNTIL.get() {
      return;
   }
   let length = u64::try_from(text.chars().count()).unwrap_or(u64::MAX);
   BUSY_UNTIL.set(
      at.saturating_add(length.saturating_mul(MS_PER_CHAR))
         .saturating_add(PAUSE_MS),
   );
   let voice = Speaker {
      loud: volume(options),
      pace: rate(options),
   };
   match sound::say(text.to_owned(), voice).await {
      Ok(()) | Err(Trouble::Busy) => {},
      Err(err) => {
         app::warn(&format!("keyword-speaker: speak: {}", err.name()));
         if !WARNED.replace(true) {
            screen::toast("Keyword Speaker can't speak on this computer");
         }
      },
   }
}

async fn message(payload: &Heard) {
   let Some(author) = payload.author() else {
      return;
   };
   if Some(author) == app::me() || app::clock() < BUSY_UNTIL.get() {
      return;
   }
   let Some(content) = payload
      .content()
      .filter(|content| !content.trim().is_empty())
   else {
      return;
   };
   let json = payload;
   let is_bot = json.truth("author/bot") == Some(true);
   let guild = payload.guild();
   let Some((keyword, options)) = PREPARED.with_borrow_mut(|cached| {
      let prepared = cached.get_or_insert_with(|| Prepared::from(Options::load()));
      if !should_listen(prepared, guild, is_bot) {
         return None;
      }
      Some((
         found_keyword(&content, &prepared.keywords)?,
         prepared.options.clone(),
      ))
   }) else {
      return;
   };
   let name = name_of_author(&json);
   let text = match options.reading {
      Reading::Whole => format!("{name} says: {}", spoken_text(&content)),
      Reading::Short => {
         let place = match (guild, payload.channel()) {
            (Some(_), Some(channel)) => {
               name_of_channel(channel).await.map_or_else(
                  || "a server channel".to_owned(),
                  |name| format!("channel {name}"),
               )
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
   options: Options,
   description: "Reads messages aloud when they contain one of your keywords",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for KeywordSpeaker {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen(Hook::Message, Event::MessageCreate, all)
         .needed("messages are not available")?;
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      message(payload).await;
   }

   async fn changed(_key: OptionsKey, options: Options) {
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
      assert_eq!(
         found_keyword("RAID now!", &keywords),
         Some("raid".to_owned())
      );
      assert_eq!(found_keyword("we are raiding", &keywords), None);
      assert_eq!(
         found_keyword("Game night at 8", &keywords),
         Some("game night".to_owned())
      );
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
