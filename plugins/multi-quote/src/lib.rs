use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   app,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen,
};

const ADD: u32 = 0;
const INSERT: u32 = 1;
const CLEAR: u32 = 2;
const MOST_QUOTES: usize = 20;
const LONGEST_QUOTE: usize = 1500;
const MESSAGE_LIMIT: usize = 2000;
const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
const DAY_MS: i64 = 86_400_000;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "links",
      title = "Add a link to each quote",
      about = "Puts a link to the original message under every quote",
      usual = false
   )]
   links: bool,
   #[option(
      key = "times",
      title = "Show when it was written",
      about = "Adds the time next to the author's name",
      usual = true
   )]
   times: bool,
}

struct Quote {
   id:      u64,
   channel: u64,
   guild:   Option<u64>,
   author:  String,
   text:    String,
}

#[derive(Default)]
struct State {
   quotes:  Vec<Quote>,
   links:   Option<bool>,
   times:   Option<bool>,
   _action: Option<Entry>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn wanted() -> (bool, bool) {
   STATE.with_borrow_mut(|state| {
      if state.links.is_none() || state.times.is_none() {
         let options = Options::load();
         state.links = Some(options.links);
         state.times = Some(options.times);
      }
      (state.links.unwrap_or(false), state.times.unwrap_or(true))
   })
}

fn author_name(message: &Message) -> String {
   let json = message;
   let author = json.at("author");
   let shown = author
      .as_ref()
      .and_then(|author| author.at("global_name"))
      .and_then(|name| name.as_text())
      .filter(|name| !name.trim().is_empty());
   shown
      .or_else(|| message.text("author/username"))
      .unwrap_or_else(|| "Someone".to_owned())
}

fn sent_at(id: u64) -> u64 {
   (id >> 22) + DISCORD_EPOCH_MS
}

fn time_text(id: u64) -> String {
   let at = sent_at(id);
   let shift = |moment: u64| {
      i64::try_from(moment).unwrap_or(0) + i64::from(app::utc_offset(moment).unwrap_or(0)) * 1000
   };
   let local = shift(at);
   let today = shift(app::clock()).div_euclid(DAY_MS);
   let clock = format!(
      "{:02}:{:02}",
      local.rem_euclid(DAY_MS) / 3_600_000,
      local.rem_euclid(DAY_MS) / 60_000 % 60
   );
   match today - local.div_euclid(DAY_MS) {
      0 => clock,
      1 => format!("yesterday {clock}"),
      days => format!("{days} days ago, {clock}"),
   }
}

fn quoted_lines(text: &str) -> String {
   let short: String = text.chars().take(LONGEST_QUOTE).collect();
   let ending = if short.len() < text.len() { "…" } else { "" };
   let mut out = String::new();
   for line in format!("{short}{ending}").lines() {
      out.push_str("> ");
      out.push_str(line);
      out.push('\n');
   }
   out
}

fn build(quotes: &[Quote], links: bool, times: bool) -> String {
   let mut ordered: Vec<&Quote> = quotes.iter().collect();
   ordered.sort_by_key(|quote| quote.id);
   let mut out = String::new();
   for quote in ordered {
      if times {
         out.push_str(&format!(
            "> **{}** · {}\n",
            quote.author,
            time_text(quote.id)
         ));
      } else {
         out.push_str(&format!("> **{}**\n", quote.author));
      }
      out.push_str(&quoted_lines(&quote.text));
      if links {
         let place = quote
            .guild
            .map_or_else(|| "@me".to_owned(), |guild| guild.to_string());
         out.push_str(&format!(
            "https://discord.com/channels/{place}/{}/{}\n",
            quote.channel, quote.id
         ));
      }
      out.push('\n');
   }
   out
}

fn add(message: &Message) {
   let (Some(id), Some(channel)) = (message.id("id"), message.channel()) else {
      screen::toast("This message can't be quoted");
      return;
   };
   let text = message.content().unwrap_or_default();
   let text = if text.trim().is_empty() {
      if message.list("attachments").is_empty() {
         String::new()
      } else {
         "(attachment)".to_owned()
      }
   } else {
      text
   };
   if text.is_empty() {
      screen::toast("This message has no text to quote");
      return;
   }
   let author = author_name(message);
   let result = STATE.with_borrow_mut(|state| {
      if state.quotes.iter().any(|quote| quote.id == id) {
         return Err("Already in the quote list");
      }
      if state.quotes.len() >= MOST_QUOTES {
         return Err("The quote list is full. Insert or clear it first");
      }
      state.quotes.push(Quote {
         id,
         channel,
         guild: message.guild(),
         author,
         text,
      });
      Ok(state.quotes.len())
   });
   match result {
      Ok(1) => screen::toast("Added to the quote list (1 message)"),
      Ok(count) => screen::toast(&format!("Added to the quote list ({count} messages)")),
      Err(reason) => screen::toast(reason),
   }
}

fn insert() {
   let (links, times) = wanted();
   let built = STATE
      .with_borrow(|state| (!state.quotes.is_empty()).then(|| build(&state.quotes, links, times)));
   let Some(text) = built else {
      screen::toast("The quote list is empty. Add messages with Quote first");
      return;
   };
   let length = text.chars().count();
   match screen::write(&text) {
      Ok(()) => {
         STATE.with_borrow_mut(|state| state.quotes.clear());
         if length > MESSAGE_LIMIT {
            screen::toast(&format!(
               "Quotes are in the message box, but they are {length} characters, more than one message"
            ));
         } else {
            screen::toast("Quotes are in the message box");
         }
      },
      Err(err) => {
         app::note(&format!("multi-quote: insert: {}", err.name()));
         screen::copy(&text);
         screen::toast("Couldn't reach the message box, so the quotes were copied");
      },
   }
}

fn child(label: &str, danger: bool) -> Choice {
   Choice {
      label: label.to_owned(),
      icon: None,
      danger,
   }
}

struct MultiQuote;

#[velacord_sdk::plugin(
   options: Options,
   description: "Collects several messages, even from different chats, and puts them into the message box as one tidy quote",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MultiQuote {
   async fn start() -> Result<(), String> {
      let action = menus::add(0u32, Menu::Message, &Row {
         face:       Choice {
            label:  "Quote".to_owned(),
            icon:   Some(Icon::Named("Quote".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   vec![
            child("Add to quote list", false),
            child("Insert quote list", false),
            child("Clear quote list", true),
         ],
      })
      .map_err(|err| err.name().to_owned())?;
      STATE.with_borrow_mut(|state| state._action = Some(action));
      Ok(())
   }

   async fn message_chosen(_tag: u32, child: Option<u32>, message: &Message) {
      match child {
         Some(ADD) | None => add(message),
         Some(INSERT) => insert(),
         Some(CLEAR) => {
            let had = STATE.with_borrow_mut(|state| std::mem::take(&mut state.quotes).len());
            if had == 0 {
               screen::toast("The quote list is already empty");
            } else {
               screen::toast("Quote list cleared");
            }
         },
         Some(_) => {},
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.links = Some(options.links);
         state.times = Some(options.times);
      });
      screen::toast("Saved");
   }
}
