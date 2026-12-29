use std::{
   cell::RefCell,
   collections::{
      HashMap,
      VecDeque,
   },
   hash::{
      DefaultHasher,
      Hash,
      Hasher,
   },
};

use velacord_sdk::{
   Spot,
   Tree,
   Verdict,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   screen::{
      self,
      Note,
      PictureShape,
   },
   typing::{
      self,
      Moment,
   },
};

const WINDOW_MS: u64 = 10 * 60_000;
const SENT_LIMIT: usize = 200;
const WAVE_LIMIT: usize = 2_000;
const SNIPPET_CHARS: usize = 90;
const MIN_TEXT_CHARS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Spread {
   #[offer(value = "3", label = "3 channels")]
   Three,
   #[offer(value = "4", label = "4 channels")]
   Four,
   #[offer(value = "5", label = "5 channels")]
   Five,
}

impl Spread {
   const fn count(self) -> usize {
      match self {
         Self::Three => 3,
         Self::Four => 4,
         Self::Five => 5,
      }
   }
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "spread",
      title = "Alert after the same message in",
      about = "How many different channels or chats within 10 minutes count as a spam wave",
      usual = Spread::Three
   )]
   spread:     Spread,
   #[option(
      key = "linksOnly",
      title = "Only messages with links or files",
      about = "Hacked accounts almost always spread links or files. Turn off to also catch plain text",
      usual = true
   )]
   links_only: bool,
   #[option(
      key = "others",
      title = "Watch other people",
      about = "Alert when someone else posts the same message in many channels",
      usual = true
   )]
   others:     bool,
   #[option(
      key = "mine",
      title = "Watch my own account",
      about = "Alert when your account posts the same message in many chats and it wasn't sent from this device",
      usual = true
   )]
   mine:       bool,
}

#[derive(Clone, Copy)]
struct Cached {
   spread:     usize,
   links_only: bool,
   others:     bool,
   mine:       bool,
}

impl From<Options> for Cached {
   fn from(options: Options) -> Self {
      Self {
         spread:     options.spread.count(),
         links_only: options.links_only,
         others:     options.others,
         mine:       options.mine,
      }
   }
}

struct Wave {
   channels: Vec<u64>,
   first:    u64,
   last:     u64,
   alerted:  bool,
}

#[derive(Default)]
struct State {
   options: Option<Cached>,
   waves:   HashMap<(u64, u64), Wave>,
   sent:    VecDeque<(u64, u64)>,
   hooks:   Vec<Listener>,
   send:    Option<typing::Watch>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn options() -> Cached {
   STATE.with_borrow_mut(|state| *state.options.get_or_insert_with(|| Options::load().into()))
}

fn normalized(text: &str) -> String {
   let mut out = String::new();
   let mut depth = 0u32;
   for letter in text.chars() {
      match letter {
         '<' => depth += 1,
         '>' if depth > 0 => depth -= 1,
         _ if depth > 0 => {},
         _ if letter.is_alphanumeric() => out.extend(letter.to_lowercase()),
         _ if letter.is_whitespace() && !out.ends_with(' ') && !out.is_empty() => out.push(' '),
         _ if ":/.".contains(letter) => out.push(letter),
         _ => {},
      }
   }
   out.trim().to_owned()
}

fn own_key(text: &str) -> String {
   text
      .split_whitespace()
      .map(|word| {
         let lower = word.to_ascii_lowercase();
         let bare = lower
            .strip_prefix("https://")
            .or_else(|| lower.strip_prefix("http://"))
            .or_else(|| lower.strip_prefix("www."));
         match bare {
            Some(rest) => {
               rest
                  .trim_start_matches("www.")
                  .split(['/', '?', '#'])
                  .next()
                  .unwrap_or_default()
                  .to_owned()
            },
            None => normalized(word),
         }
      })
      .filter(|word| !word.is_empty())
      .collect::<Vec<_>>()
      .join(" ")
}

fn fingerprint(text: &str) -> u64 {
   let mut hasher = DefaultHasher::new();
   text.hash(&mut hasher);
   hasher.finish()
}

fn has_link(text: &str) -> bool {
   let lower = text.to_ascii_lowercase();
   lower.contains("http://")
      || lower.contains("https://")
      || lower.contains("discord.gg/")
      || lower.contains("www.")
}

fn snippet(text: &str) -> String {
   let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= SNIPPET_CHARS {
      return flat;
   }
   let cut = flat.chars().take(SNIPPET_CHARS).collect::<String>();
   format!("{}…", cut.trim_end())
}

fn id_of(value: Option<Tree>) -> Option<u64> {
   value.and_then(|value| value.as_id())
}

fn text_of(value: Option<Tree>) -> Option<String> {
   value
      .and_then(|value| value.as_text())
      .filter(|text| !text.is_empty())
}

fn files_key(json: &Tree) -> String {
   json
      .list("attachments")
      .iter()
      .map(|file| {
         format!(
            "{}:{}",
            text_of(file.at("filename")).unwrap_or_default(),
            file.id("size").unwrap_or(0)
         )
      })
      .collect::<Vec<_>>()
      .join("|")
}

fn remember_sent(text: &str) {
   let key = own_key(text);
   if key.is_empty() {
      return;
   }
   let at = app::clock();
   STATE.with_borrow_mut(|state| {
      state.sent.push_back((fingerprint(&key), at));
      while state.sent.len() > SENT_LIMIT {
         state.sent.pop_front();
      }
   });
}

fn sent_here(print: u64) -> bool {
   let cutoff = app::clock().saturating_sub(WINDOW_MS * 3);
   STATE.with_borrow(|state| {
      state
         .sent
         .iter()
         .any(|(sent, at)| *sent == print && *at >= cutoff)
   })
}

fn prune(state: &mut State, at: u64) {
   let cutoff = at.saturating_sub(WINDOW_MS);
   state.waves.retain(|_, wave| wave.last >= cutoff);
   if state.waves.len() > WAVE_LIMIT {
      state.waves.clear();
   }
}

fn track(author: u64, print: u64, channel: u64, at: u64, needed: usize) -> Option<(usize, u64)> {
   STATE.with_borrow_mut(|state| {
      prune(state, at);
      let wave = state.waves.entry((author, print)).or_insert(Wave {
         channels: Vec::new(),
         first:    at,
         last:     at,
         alerted:  false,
      });
      wave.last = at;
      if !wave.channels.contains(&channel) {
         wave.channels.push(channel);
      }
      if wave.alerted || wave.channels.len() < needed {
         return None;
      }
      wave.alerted = true;
      Some((wave.channels.len(), at.saturating_sub(wave.first)))
   })
}

fn minutes(ms: u64) -> String {
   let minutes = ms.div_ceil(60_000).max(1);
   if minutes == 1 {
      "1 minute".to_owned()
   } else {
      format!("{minutes} minutes")
   }
}

fn avatar_of(author: &Tree, user: u64) -> Option<String> {
   text_of(author.at("avatar"))
      .map(|hash| format!("https://cdn.discordapp.com/avatars/{user}/{hash}.png?size=128"))
}

fn on_message(json: &Tree) {
   let options = options();
   let Some(author) = json.at("author") else {
      return;
   };
   if author.truth("bot").unwrap_or(false) || json.at("webhook_id").is_some() {
      return;
   }
   let kind = json.id("type").unwrap_or(0);
   if kind != 0 && kind != 19 {
      return;
   }
   let flags = json.id("flags").unwrap_or(0);
   if flags & 0b11 != 0 {
      return;
   }
   let (Some(user), Some(channel)) = (id_of(author.at("id")), id_of(json.at("channel_id"))) else {
      return;
   };
   let mine = app::me() == Some(user);
   if (mine && !options.mine) || (!mine && !options.others) {
      return;
   }
   let content = text_of(json.at("content")).unwrap_or_default();
   let text = normalized(&content);
   let files = files_key(json);
   if mine && text.is_empty() {
      return;
   }
   if text.chars().count() < MIN_TEXT_CHARS && files.is_empty() {
      return;
   }
   if options.links_only && !has_link(&content) && files.is_empty() {
      return;
   }
   let print = if mine {
      let own = fingerprint(&own_key(&content));
      if sent_here(own) {
         return;
      }
      own
   } else {
      fingerprint(&format!("{text}#{files}"))
   };
   let Some((count, span)) = track(user, print, channel, app::clock(), options.spread) else {
      return;
   };
   let quote = if content.trim().is_empty() {
      "a file".to_owned()
   } else {
      format!("“{}”", snippet(&content))
   };
   if mine {
      screen::notify(
         &Note::new("Your account is sending the same message in many places", &format!(
            "{count} chats in {}, not from this device: {quote}. If this wasn't you, change your password now and log out unknown devices in Settings, Devices.",
            minutes(span)
         )).stay());
      return;
   }
   let name = text_of(author.at("global_name"))
      .or_else(|| text_of(author.at("username")))
      .unwrap_or_else(|| "Someone".to_owned());
   let title = format!("{name} is posting the same message everywhere");
   let body = format!(
      "Seen in {count} channels within {}: {quote}. Their account may be hacked, so don't open links or files from it.",
      minutes(span)
   );
   match avatar_of(&author, user) {
      Some(url) => screen::notify(&Note::new(&title, &body).with(&url, PictureShape::Circle)),
      None => screen::notify(&Note::new(&title, &body)),
   }
}

struct SpamWaveAlert;

#[velacord_sdk::plugin(
   options: Options,
   description: "Warns you when someone, or your own account, suddenly posts the same message in many channels, a common sign of a hacked account",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for SpamWaveAlert {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let hook = events::listen(0u32, Event::MessageCreate, all)
         .inspect_err(|err| app::warn(&format!("spam-wave-alert: no messages: {err:?}")))?;
      let send = typing::follow(0u32, Moment::Send)?;
      STATE.with_borrow_mut(|state| {
         state.hooks = vec![hook];
         state.send = Some(send);
         state.options = Some(Options::load().into());
      });
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      on_message(payload);
   }

   fn before_send(_tag: u32, text: String, _place: Spot) -> Verdict {
      remember_sent(&text);
      Verdict::Keep
   }

   async fn account(_user: u64) {
      STATE.with_borrow_mut(|state| {
         state.waves.clear();
         state.sent.clear();
      });
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.options = Some(options.into()));
   }
}
