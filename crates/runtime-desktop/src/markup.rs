use std::{
   collections::HashSet,
   sync::{
      Arc,
      Mutex,
      OnceLock,
      PoisonError,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::markup::{
   self,
   Clock,
   Markup,
   Names,
   Server,
};

use crate::mana_theme::{
   color_to_hsla,
   read_token,
   velacord_palette,
};

#[derive(Debug, PartialEq, Eq)]
pub struct Prepared {
   pub markup: Markup,
   pub names:  Names,
}

pub fn prepare(text: &str, message_id: u64) -> Option<Arc<Prepared>> {
   if text.trim().is_empty() {
      return None;
   }
   let markup = markup::parse(text);
   let names = markup::names_for(&markup, message_id, live_guild(message_id));
   Some(Arc::new(Prepared { markup, names }))
}

fn live_guild(id: u64) -> Server {
   live_server(id).unwrap_or(Server::Unknown)
}

fn live_server(id: u64) -> Option<Server> {
   #[derive(serde::Deserialize)]
   struct Placed {
      channel_id: Option<String>,
      guild_id:   Option<String>,
   }
   let json = crate::rows::json(id)?;
   let placed = serde_json::from_str::<Placed>(&json).ok()?;
   if let Some(guild) = placed.guild_id.and_then(|guild| guild.parse().ok()) {
      return Some(Server::In(guild));
   }
   let channel = placed.channel_id?.parse().ok()?;
   let state = phoenix_runtime::state()?;
   let database = phoenix_runtime::store::database(&state.files_dir()).ok()?;
   Some(markup::channel_guild(&database, channel).map_or(Server::Direct, Server::In))
}

pub fn clock() -> Clock {
   static HOUR12: OnceLock<bool> = OnceLock::new();
   Clock::local(*HOUR12.get_or_init(markup::hour12))
}

pub fn now() -> i64 {
   std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(i64::MAX))
}

static REVEALED: Mutex<Option<HashSet<u64>>> = Mutex::new(None);

const REVEALED_LIMIT: usize = 4096;

pub const fn spoiler_key(message: u64, line: usize, span: usize) -> u64 {
   let mix = message
      .rotate_left(17)
      .wrapping_add((line as u64) << 32)
      .wrapping_add(span as u64)
      .wrapping_mul(0x9E37_79B9_7F4A_7C15);
   mix | 1
}

pub fn revealed(key: u64) -> bool {
   REVEALED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .is_some_and(|open| open.contains(&key))
}

pub fn reveal(key: u64) {
   let mut guard = REVEALED.lock().unwrap_or_else(PoisonError::into_inner);
   let open = guard.get_or_insert_with(HashSet::new);
   if open.len() >= REVEALED_LIMIT {
      open.clear();
   }
   open.insert(key);
   drop(guard);
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
   pub text:             [f32; 4],
   pub muted:            [f32; 4],
   pub link:             [f32; 4],
   pub mention_fg:       [f32; 4],
   pub mention_bg:       [f32; 4],
   pub code_bg:          [f32; 4],
   pub border:           [f32; 4],
   pub quote:            [f32; 4],
   pub spoiler_hidden:   [f32; 4],
   pub spoiler_revealed: [f32; 4],
}

pub fn palette() -> Palette {
   static CACHED: Mutex<Option<(Instant, Palette)>> = Mutex::new(None);
   let mut cached = CACHED.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some((at, palette)) = *cached
      && at.elapsed() < Duration::from_secs(1)
   {
      return palette;
   }
   let base = velacord_palette();
   let pick = |names: &[&str], fallback: [f32; 4]| {
      names
         .iter()
         .find_map(|name| read_token(name))
         .map_or(fallback, |color| color_to_hsla(color, None))
   };
   let text = color_to_hsla(base.text, None);
   let muted = color_to_hsla(base.text_muted, None);
   let accent = color_to_hsla(base.accent, None);
   let palette = Palette {
      text,
      muted,
      link: pick(&["text-link"], accent),
      mention_fg: pick(&["mention-foreground"], text),
      mention_bg: pick(&["mention-background"], [accent[0], accent[1], accent[2], 0.3]),
      code_bg: pick(&["background-code"], color_to_hsla(base.bg_code, None)),
      border: color_to_hsla(base.border, None),
      quote: pick(&["border-strong", "border-normal"], [muted[0], muted[1], muted[2], 0.5]),
      spoiler_hidden: pick(&["spoiler-hidden-background"], color_to_hsla(base.bg_code, None)),
      spoiler_revealed: pick(
         &["spoiler-revealed-background"],
         color_to_hsla(base.bg_code, Some(0.6)),
      ),
   };
   *cached = Some((Instant::now(), palette));
   palette
}
