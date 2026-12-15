mod clock;
mod history;
mod kit;
mod names;

use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   host::current_user,
   json::Value,
   log::{
      Level,
      write,
   },
   navigation::open_message,
   types::Place,
   ui::{
      ButtonStyle,
      Mounted,
      Node,
      Space,
      TextStyle,
      open_page,
      open_url,
      toast,
   },
};

const PLUGIN: &str = "catch-up";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const FIRST_NEW: u32 = 3;
const JUMP_BASE: u32 = 10_000;
const LINK_BASE: u32 = 20_000;
const SCANNED: usize = 500;
const TOP_PEOPLE: usize = 8;
const MOST_LISTED: usize = 10;

struct Summary {
   messages:  Vec<Value>,
   found_me:  bool,
   people:    Vec<(String, usize)>,
   for_you:   Vec<(u64, String)>,
   questions: Vec<(u64, String)>,
   links:     Vec<(u64, String)>,
   media:     usize,
}

struct Shown {
   _mounted: Mounted,
   _root:    Node,
   jumps:    Vec<u64>,
   links:    Vec<String>,
   first:    Option<u64>,
   channel:  u64,
   guild:    Option<u64>,
}

thread_local! {
   static SLASH: RefCell<Option<Command>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

fn content(message: &Value) -> String {
   message.get("content").and_then(|content| content.text()).unwrap_or_default()
}

fn links_in(text: &str) -> Vec<String> {
   text
      .split_whitespace()
      .filter_map(|word| {
         let start = word.find("https://").or_else(|| word.find("http://"))?;
         let link = word[start..].trim_end_matches(['.', ',', ')', '>', '!', '?', '*', '_', '|']);
         (link.len() > 10).then(|| link.to_owned())
      })
      .collect()
}

fn addressed_to(message: &Value, me: u64) -> bool {
   let mentioned = message
      .get("mentions")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .any(|user| history::id_of(user.get("id")) == Some(me));
   let replied = message
      .get("referenced_message")
      .and_then(|reference| reference.get("author"))
      .and_then(|author| history::id_of(author.get("id")))
      == Some(me);
   mentioned || replied
}

fn summarize(mut messages: Vec<Value>, me: u64) -> Summary {
   messages.sort_by_key(|message| history::message_id(message).unwrap_or(0));
   let last_mine = messages.iter().rposition(|message| history::author_id(message) == Some(me));
   let found_me = last_mine.is_some();
   let fresh = match last_mine {
      Some(at) => messages.split_off(at + 1),
      None => messages,
   };
   let mut counts: HashMap<String, usize> = HashMap::new();
   let mut for_you = Vec::new();
   let mut questions = Vec::new();
   let mut links = Vec::new();
   let mut media_count = 0;
   for message in &fresh {
      let Some(id) = history::message_id(message) else {
         continue;
      };
      let name = history::author_name(message);
      *counts.entry(name.clone()).or_default() += 1;
      let text = content(message);
      let preview = format!("{name}: {}", kit::clip(&text, 160));
      if addressed_to(message, me) {
         for_you.push((id, preview.clone()));
      }
      let plain = text.split_whitespace().filter(|word| !word.contains("://")).collect::<Vec<_>>().join(" ");
      if plain.contains('?') && plain.len() > 8 {
         questions.push((id, preview));
      }
      for link in links_in(&text) {
         if !links.iter().any(|(_, known)| *known == link) {
            links.push((id, link));
         }
      }
      media_count += message
         .get("attachments")
         .map(|list| list.items())
         .unwrap_or_default()
         .iter()
         .filter(|attachment| history::text_of(attachment, "url").is_some())
         .count();
   }
   let mut people = counts.into_iter().collect::<Vec<_>>();
   people.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
   Summary {
      messages: fresh,
      found_me,
      people,
      for_you,
      questions,
      links,
      media: media_count,
   }
}

fn jump_rows(card: &Node, rows: &[(u64, String)], jumps: &mut Vec<u64>) -> Option<()> {
   for (id, preview) in rows.iter().rev().take(MOST_LISTED) {
      let line = kit::row(0, Space::Sm)?;
      let words = kit::column(0, Space::Xs)?;
      kit::add(&words, kit::text(preview, TextStyle::Body));
      kit::add(&words, kit::text(&clock::short(clock::snowflake_ms(*id)), TextStyle::Muted));
      line.insert(&words, None);
      let offset = u32::try_from(jumps.len()).ok()?;
      jumps.push(*id);
      kit::add(&line, kit::button(JUMP_BASE + offset, "Go to message", ButtonStyle::Ghost));
      card.insert(&line, None);
   }
   Some(())
}

fn build(title: &str, summary: &Summary) -> Option<(Node, Mounted, Vec<u64>, Vec<String>)> {
   let root = kit::column(PAGE_ROOT, Space::Md)?;
   let body = kit::scroll()?;
   let column = kit::column(0, Space::Md)?;
   let intro = if summary.found_me {
      "Everything written here since your last message."
   } else {
      "You haven't written in the recent messages here, so this covers the newest 500."
   };
   kit::add(&column, kit::text(intro, TextStyle::Muted));
   let stats = kit::row(0, Space::Sm)?;
   kit::add(&stats, kit::stat("New messages", &summary.messages.len().to_string(), None, None));
   kit::add(&stats, kit::stat("People", &summary.people.len().to_string(), None, None));
   kit::add(&stats, kit::stat("For you", &summary.for_you.len().to_string(), Some("Mentions and replies"), None));
   kit::add(&stats, kit::stat("Links", &summary.links.len().to_string(), None, None));
   kit::add(&stats, kit::stat("Files and pictures", &summary.media.to_string(), None, None));
   kit::add(&column, Some(stats));
   let actions = kit::row(0, Space::Sm)?;
   kit::add(&actions, kit::button(FIRST_NEW, "Go to the first new message", ButtonStyle::Primary));
   kit::add(&column, Some(actions));
   let people = kit::card(Some("Who wrote"), None)?;
   for (name, count) in summary.people.iter().take(TOP_PEOPLE) {
      kit::add(&people, kit::text(&format!("{name}: {}", kit::count(*count, "message", "messages")), TextStyle::Body));
   }
   if summary.people.len() > TOP_PEOPLE {
      kit::add(
         &people,
         kit::text(&format!("and {} more", summary.people.len() - TOP_PEOPLE), TextStyle::Muted),
      );
   }
   column.insert(&people, None);
   let mut jumps = Vec::new();
   if !summary.for_you.is_empty() {
      let card = kit::card(Some("For you"), None)?;
      jump_rows(&card, &summary.for_you, &mut jumps)?;
      column.insert(&card, None);
   }
   if !summary.questions.is_empty() {
      let card = kit::card(Some("Questions"), None)?;
      jump_rows(&card, &summary.questions, &mut jumps)?;
      column.insert(&card, None);
   }
   let mut links = Vec::new();
   if !summary.links.is_empty() {
      let card = kit::card(Some("Links"), None)?;
      for (_, link) in summary.links.iter().rev().take(MOST_LISTED) {
         let line = kit::row(0, Space::Sm)?;
         kit::add(&line, kit::text(&kit::clip(link, 100), TextStyle::Body));
         let offset = u32::try_from(links.len()).ok()?;
         links.push(link.clone());
         kit::add(&line, kit::button(LINK_BASE + offset, "Open link", ButtonStyle::Ghost));
         card.insert(&line, None);
      }
      column.insert(&card, None);
   }
   body.insert(&column, None);
   root.insert(&body, None);
   let mounted = open_page(title, &root)
      .inspect_err(|err| write(Level::Warn, &format!("{PLUGIN}: page: {}", err.name())))
      .ok()?;
   Some((root, mounted, jumps, links))
}

async fn show(place: Place) {
   let Some(channel) = place.channel else {
      toast("Open a channel or chat first");
      return;
   };
   let Some(me) = current_user() else {
      toast("Discord is still starting. Try again in a moment");
      return;
   };
   if BUSY.replace(true) {
      toast("Still reading, one moment");
      return;
   }
   let result = history::recent(PLUGIN, channel, SCANNED).await;
   BUSY.set(false);
   let messages = match result {
      Ok(messages) => messages,
      Err(failure) => {
         toast(failure.sentence());
         return;
      },
   };
   if messages.is_empty() {
      toast("There are no messages here yet");
      return;
   }
   let summary = summarize(messages, me);
   if summary.messages.is_empty() {
      toast("Nothing new since your last message here");
      return;
   }
   let first = summary.messages.first().and_then(history::message_id);
   let title = names::place_title(PLUGIN, channel, "Catch up").await;
   SHOWN.set(None);
   match build(&title, &summary) {
      Some((root, mounted, jumps, links)) => SHOWN.set(Some(Shown {
         _mounted: mounted,
         _root: root,
         jumps,
         links,
         first,
         channel,
         guild: place.guild,
      })),
      None => toast("The summary could not be opened"),
   }
}

fn jump(pick: impl FnOnce(&Shown) -> Option<u64>) {
   let target = SHOWN.with_borrow(|shown| {
      let shown = shown.as_ref()?;
      Some((pick(shown)?, shown.channel, shown.guild))
   });
   match target {
      Some((id, channel, guild)) => {
         if open_message(guild, channel, id).is_err() {
            toast("Couldn't jump to that message");
         }
      },
      None => toast("That message is no longer listed"),
   }
}

struct CatchUp;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read, navigation],
   description: "Adds a /catchup command that sums up what happened in a chat since your last message: who wrote, what was for you, questions and links",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for CatchUp {
   async fn init() -> Result<(), String> {
      let command = register(COMMAND, "catchup", "Sum up what you missed in this chat", None)
         .map_err(|err| format!("no /catchup command: {}", err.name()))?;
      SLASH.set(Some(command));
      Ok(())
   }

   async fn command(_tag: u32, _args: String, place: Place) -> Outcome {
      show(place).await;
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if !matches!(event, Event::Press) {
         if tag == PAGE_ROOT && matches!(event, Event::Dismissed) {
            SHOWN.set(None);
         }
         return;
      }
      match tag {
         FIRST_NEW => jump(|shown| shown.first),
         tag if tag >= LINK_BASE => {
            let link = SHOWN.with_borrow(|shown| {
               shown.as_ref()?.links.get(usize::try_from(tag - LINK_BASE).ok()?).cloned()
            });
            match link {
               Some(link) => {
                  if open_url(&link).is_err() {
                     toast("Couldn't open that link");
                  }
               },
               None => toast("That link is no longer listed"),
            }
         },
         tag if tag >= JUMP_BASE => {
            jump(|shown| shown.jumps.get(usize::try_from(tag - JUMP_BASE).ok()?).copied());
         },
         _ => {},
      }
   }
}
