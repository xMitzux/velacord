use velacord_sdk::{
   Hold,
   Message,
   app,
   clock,
   clock::Moment,
   menus,
   menus::{
      Choice,
      Menu,
      Row,
   },
   names,
   screen,
};

const ADD: u32 = 0;
const INSERT: u32 = 1;
const CLEAR: u32 = 2;
const MOST_QUOTES: usize = 20;
const LONGEST_QUOTE: usize = 1500;
const MESSAGE_LIMIT: usize = 2000;
velacord_sdk::options! {
   links = switch(off),
      "Add a link to each quote",
      "Puts a link to the original message under every quote";

   times = switch(on),
      "Show when it was written",
      "Adds the time next to the author's name";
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
   quotes: Vec<Quote>,
   links:  Option<bool>,
   times:  Option<bool>,
}

velacord_sdk::memory! {
   STATE: State;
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

fn time_text(id: u64) -> String {
   let sent = Moment::here(clock::made(id));
   let time = sent.time();
   match clock::today() - sent.day() {
      0 => time,
      1 => format!("yesterday {time}"),
      days => format!("{days} days ago, {time}"),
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
   let author = names::author(message);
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
   Choice::new(label).risky_if(danger)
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
      menus::add(
         0u32,
         Menu::Message,
         &Row::new("Quote", "Quote").with(vec![
            child("Add to quote list", false),
            child("Insert quote list", false),
            child("Clear quote list", true),
         ]),
      )
      .hold()?;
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
