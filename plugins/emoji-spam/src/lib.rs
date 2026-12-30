mod emojis;

use velacord_sdk::{
   Icon,
   Message,
   Trouble,
   app,
   coding,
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

velacord_sdk::options! {
   series = lines("Fire: 🔥⚡💥\nHype: 🎉🥳🎊🙌\nSad: 😢💧🥺\nClown: 🤡🎭🍿"),
      "Series",
      "One row per line: a name, a colon, then the emojis. Start the line with ! to send them as super reactions";

   words = line("OK, YES, NO, WHY, NICE"),
      "Words you can spell out",
      "Short words with commas between them. They are written in letter emojis";
}

#[derive(Clone)]
struct Series {
   label:  String,
   emojis: Vec<String>,
   burst:  bool,
}

impl Series {
   fn read(line: &str) -> Option<Self> {
      let (label, typed) = line.split_once(':')?;
      let label = label.trim();
      let loud = label.strip_prefix('!');
      let mut series = Self {
         label:  loud.unwrap_or(label).trim().to_owned(),
         emojis: emojis::split(typed),
         burst:  loud.is_some(),
      };
      series.emojis.truncate(MOST_REACTIONS);
      (!series.label.is_empty() && !series.emojis.is_empty()).then_some(series)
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

velacord_sdk::memory! {
   STATE: State;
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
      Some(menus::add(
         REACT,
         Menu::Message,
         &Row::of(choice("React With a Series", Some("ReactionPlus"))).with(
            series
               .iter()
               .map(|series| choice(&series.label, None))
               .collect(),
         ),
      )?)
   };
   STATE.with_borrow_mut(|state| {
      state.series = series;
      state.row = row;
   });
   Ok(())
}

async fn react(channel: u64, message: u64, emoji: &str, burst: bool) -> Result<(), String> {
   let kind = if burst { "?type=1" } else { "" };
   match rest::send(
      Method::Put,
      format!(
         "/channels/{channel}/messages/{message}/reactions/{}/@me{kind}",
         coding::percent(emoji)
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
            "{} of {} went through, then: {reason}",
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
