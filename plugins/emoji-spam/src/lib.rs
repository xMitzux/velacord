mod emojis;

use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Trouble,
   app,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   rest::{
      self,
      Method,
   },
   screen,
};

const REACT: u32 = 1;
const PAUSE_MS: u32 = 400;
const MOST_REACTIONS: usize = 20;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "series",
      title = "Series",
      about = "One row per line: a name, a colon, then the emojis. Start the line with ! to send them as super reactions",
      usual = "Fire: 🔥💀😭\nHype: 🔥💯🚀🙌\nSad: 😭💔🥀\nClown: 🤡🎪🎈",
      lines
   )]
   series: String,
   #[option(
      key = "words",
      title = "Words to spell",
      about = "Short words with commas between them. They are written in letter emojis",
      usual = "W, L, OK, YES, NO"
   )]
   words:  String,
}

#[derive(Clone)]
struct Series {
   label:  String,
   emojis: Vec<String>,
   burst:  bool,
}

impl Series {
   fn read(line: &str) -> Option<Self> {
      let line = line.trim();
      let (burst, line) = line
         .strip_prefix('!')
         .map_or((false, line), |rest| (true, rest));
      let (name, typed) = line.split_once(':')?;
      let mut emojis = emojis::split(typed);
      emojis.truncate(MOST_REACTIONS);
      if name.trim().is_empty() || emojis.is_empty() {
         return None;
      }
      Some(Self {
         label: name.trim().to_owned(),
         emojis,
         burst,
      })
   }

   fn spell(word: &str) -> Option<Self> {
      let word = word.trim();
      let emojis = emojis::spell(word).filter(|emojis| emojis.len() <= MOST_REACTIONS)?;
      Some(Self {
         label: format!("Spell {word}"),
         emojis,
         burst: false,
      })
   }
}

#[derive(Default)]
struct State {
   series: Vec<Series>,
   row:    Option<Entry>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn choice(label: &str, icon: Option<&str>) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   icon.map(|name| Icon::Named(name.to_owned())),
      danger: false,
   }
}

fn offer(options: &Options) -> Result<(), Trouble> {
   let series = options
      .series
      .lines()
      .filter_map(Series::read)
      .chain(options.words.split([',', '\n']).filter_map(Series::spell))
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.row = None);
   let row = if series.is_empty() {
      None
   } else {
      Some(menus::add(REACT, Menu::Message, &Row {
         face:       choice("Add Reaction Series", Some("ReactionPlus")),
         order:      0,
         asks_first: false,
         children:   series
            .iter()
            .map(|series| choice(&series.label, None))
            .collect(),
      })?)
   };
   STATE.with_borrow_mut(|state| {
      state.series = series;
      state.row = row;
   });
   Ok(())
}

fn escaped(emoji: &str) -> String {
   let mut out = String::with_capacity(emoji.len() * 3);
   for byte in emoji.bytes() {
      if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':') {
         out.push(char::from(byte));
      } else {
         out.push_str(&format!("%{byte:02X}"));
      }
   }
   out
}

async fn react(channel: u64, message: u64, emoji: &str, burst: bool) -> Result<(), String> {
   let kind = if burst { "?type=1" } else { "" };
   match rest::send(
      Method::Put,
      format!(
         "/channels/{channel}/messages/{message}/reactions/{}/@me{kind}",
         escaped(emoji)
      ),
      None,
   )
   .await
   {
      Ok(response) if (200..300).contains(&response.status) => Ok(()),
      Ok(response) => Err(format!("HTTP {}", response.status)),
      Err(err) => {
         app::warn(&format!(
            "emoji-spam: Discord was not reached: {}",
            err.name()
         ));
         Err("Discord could not be reached".to_owned())
      },
   }
}

async fn react_with_all(channel: u64, message: u64, series: &Series) {
   for (index, emoji) in series.emojis.iter().enumerate() {
      if index > 0 {
         app::sleep(PAUSE_MS).await;
      }
      if let Err(reason) = react(channel, message, emoji, series.burst).await {
         screen::toast(&format!(
            "Stopped at {} of {}: {reason}",
            index + 1,
            series.emojis.len()
         ));
         return;
      }
   }
}

struct EmojiSpam;

#[velacord_sdk::plugin(
   options: Options,
   description: "Adds a whole row of reactions to a message with one click, or writes a short word with letter emojis",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for EmojiSpam {
   async fn start() -> Result<(), String> {
      offer(&Options::load())?;
      Ok(())
   }

   async fn message_chosen(_tag: u32, child: Option<u32>, message: &Message) {
      let picked = child.and_then(|index| usize::try_from(index).ok());
      let series = STATE.with_borrow(|state| state.series.get(picked?).cloned());
      let Some(series) = series else {
         screen::toast("Pick a row from the list");
         return;
      };
      match (message.channel(), message.id("id")) {
         (Some(channel), Some(id)) => react_with_all(channel, id, &series).await,
         _ => screen::toast("Reactions can't be added to this message"),
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      if let Err(err) = offer(&options) {
         app::warn(&format!(
            "emoji-spam: the new rows are not in the menu: {}",
            err.name()
         ));
      }
   }
}
