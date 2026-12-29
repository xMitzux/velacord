use std::{
   collections::HashSet,
   sync::{
      Arc,
      LazyLock,
      Mutex,
      OnceLock,
   },
   time::{
      Duration,
      Instant,
      SystemTime,
   },
};

use phoenix_runtime::{
   markup::{
      self,
      Clock,
      KnownNames,
      Markup,
      Server,
   },
   store,
};
use serde::Deserialize;

use crate::{
   mana_theme::{
      color_to_hsla,
      read_token,
      velacord_palette,
   },
   switches::locked,
};

type Hsla = [f32; 4];

#[derive(Debug, PartialEq, Eq)]
pub struct ReadyText {
   pub markup: Markup,
   pub names:  KnownNames,
}

pub fn prepare(text: &str, message_id: u64) -> Option<Arc<ReadyText>> {
   (!text.trim().is_empty()).then(|| {
      let markup = markup::parse(text);
      let server = server_of(message_id).unwrap_or(Server::Unknown);
      let names = markup::names_for(&markup, message_id, server);
      Arc::new(ReadyText { markup, names })
   })
}

#[derive(Debug, PartialEq, Eq)]
enum Place {
   Server(u64),
   Channel(u64),
}

fn place_in(json: &str) -> Option<Place> {
   #[derive(Deserialize)]
   struct Ids {
      guild_id:   Option<String>,
      channel_id: Option<String>,
   }
   let ids: Ids = serde_json::from_str(json).ok()?;
   let number = |id: Option<String>| id?.parse().ok();
   number(ids.guild_id)
      .map(Place::Server)
      .or_else(|| number(ids.channel_id).map(Place::Channel))
}

fn server_of(message: u64) -> Option<Server> {
   let channel = match place_in(&crate::rows::json(message)?)? {
      Place::Server(id) => return Some(Server::In(id)),
      Place::Channel(id) => id,
   };
   let files = phoenix_runtime::state()?.files_dir();
   let database = store::database(&files).ok()?;
   let server = markup::channel_guild(&database, channel);
   Some(server.map_or(Server::Direct, Server::In))
}

pub fn clock() -> Clock {
   static HOUR12: OnceLock<bool> = OnceLock::new();
   Clock::local(*HOUR12.get_or_init(markup::half_day))
}

pub fn now() -> i64 {
   let since = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
   i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
}

pub const fn spoiler_key(message: u64, line: usize, span: usize) -> u64 {
   let place = ((line as u64) << 32).wrapping_add(span as u64);
   let key = message.rotate_left(17).wrapping_add(place);
   key.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1
}

#[derive(Default)]
struct Opened(HashSet<u64>);

impl Opened {
   const MOST: usize = 4096;

   fn add(&mut self, key: u64) {
      if self.0.len() >= Self::MOST {
         self.0.clear();
      }
      self.0.insert(key);
   }
}

static OPENED: LazyLock<Mutex<Opened>> = LazyLock::new(Mutex::default);

pub fn revealed(key: u64) -> bool {
   locked(&OPENED).0.contains(&key)
}

pub fn reveal(key: u64) {
   locked(&OPENED).add(key);
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
   pub text:             Hsla,
   pub muted:            Hsla,
   pub link:             Hsla,
   pub mention_fg:       Hsla,
   pub mention_bg:       Hsla,
   pub code_bg:          Hsla,
   pub border:           Hsla,
   pub quote:            Hsla,
   pub spoiler_hidden:   Hsla,
   pub spoiler_revealed: Hsla,
}

const fn faded([hue, saturation, light, _]: Hsla, alpha: f32) -> Hsla {
   [hue, saturation, light, alpha]
}

impl Palette {
   fn current() -> Self {
      let own = velacord_palette();
      let [text, muted, accent, code, border] = [
         own.text,
         own.quiet_text,
         own.accent,
         own.code_back,
         own.border,
      ]
      .map(|color| color_to_hsla(color, None));
      let themed = |token| read_token(token).map(|color| color_to_hsla(color, None));
      Self {
         text,
         muted,
         border,
         code_bg: themed("background-code").unwrap_or(code),
         link: themed("text-link").unwrap_or(accent),
         mention_fg: themed("mention-foreground").unwrap_or(text),
         mention_bg: themed("mention-background").unwrap_or_else(|| faded(accent, 0.3)),
         quote: themed("border-strong")
            .or_else(|| themed("border-normal"))
            .unwrap_or_else(|| faded(muted, 0.5)),
         spoiler_hidden: themed("spoiler-hidden-background").unwrap_or(code),
         spoiler_revealed: themed("spoiler-revealed-background")
            .unwrap_or_else(|| faded(code, 0.6)),
      }
   }
}

pub fn palette() -> Palette {
   static LAST: Mutex<Option<(Instant, Palette)>> = Mutex::new(None);
   let mut last = locked(&LAST);
   if last.is_some_and(|(read, _)| read.elapsed() >= Duration::from_secs(1)) {
      *last = None;
   }
   last
      .get_or_insert_with(|| (Instant::now(), Palette::current()))
      .1
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_message_names_its_server_or_its_channel() {
      let both = r#"{"guild_id":"7","channel_id":"8"}"#;
      assert_eq!(place_in(both), Some(Place::Server(7)));
      let direct = r#"{"channel_id":"8"}"#;
      assert_eq!(place_in(direct), Some(Place::Channel(8)));
      let odd = r#"{"guild_id":"x","channel_id":"8"}"#;
      assert_eq!(place_in(odd), Some(Place::Channel(8)));
      assert_eq!(place_in("{}"), None);
      assert_eq!(place_in("no json"), None);
   }

   #[test]
   fn blank_text_draws_nothing() {
      assert!(prepare(" \n\t", 1).is_none());
      assert!(prepare("text", 1).is_some());
   }

   #[test]
   fn every_spoiler_of_a_message_has_its_own_key() {
      let keys = [(1, 0, 0), (1, 0, 2), (1, 1, 0), (3, 0, 0)]
         .map(|(message, line, span)| spoiler_key(message, line, span));
      assert_eq!(keys.iter().collect::<HashSet<_>>().len(), 4);
      assert!(keys.iter().all(|key| key % 2 == 1));
   }

   #[test]
   fn opened_spoilers_stay_open_until_there_are_too_many() {
      let mut opened = Opened::default();
      for key in 0..Opened::MOST as u64 {
         opened.add(key);
      }
      assert!(opened.0.contains(&0));
      opened.add(u64::MAX);
      assert_eq!(opened.0.len(), 1);
   }

   #[test]
   fn the_colors_stay_for_a_moment() {
      let first = palette();
      assert_eq!(
         palette().text.map(f32::to_bits),
         first.text.map(f32::to_bits)
      );
      assert!((faded(first.text, 0.5)[3] - 0.5).abs() < f32::EPSILON);
   }

   #[test]
   fn only_the_spoiler_that_was_clicked_is_open() {
      let [clicked, other] = [2, 3].map(|span| spoiler_key(900_020, 1, span));
      assert!(!revealed(clicked));
      reveal(clicked);
      assert!(revealed(clicked) && !revealed(other));
   }
}
