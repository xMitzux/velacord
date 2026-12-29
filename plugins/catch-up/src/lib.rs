mod clock;
mod history;
mod names;
use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Spot,
   Tree,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   screen,
   travel,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
   wording,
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
   messages:  Vec<Tree>,
   found_me:  bool,
   people:    Vec<(String, usize)>,
   for_you:   Vec<(u64, String)>,
   questions: Vec<(u64, String)>,
   links:     Vec<(u64, String)>,
   media:     usize,
}

struct Shown {
   _mounted: screen::Shown,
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

fn content(message: &Tree) -> String {
   message.text("content").unwrap_or_default()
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

fn addressed_to(message: &Tree, me: u64) -> bool {
   let mentioned = message
      .list("mentions")
      .iter()
      .any(|user| history::id_of(user.at("id")) == Some(me));
   let replied = message
      .at("referenced_message")
      .and_then(|reference| reference.at("author"))
      .and_then(|author| history::id_of(author.at("id")))
      == Some(me);
   mentioned || replied
}

fn summarize(mut messages: Vec<Tree>, me: u64) -> Summary {
   messages.sort_by_key(|message| history::message_id(message).unwrap_or(0));
   let last_mine = messages
      .iter()
      .rposition(|message| history::author_id(message) == Some(me));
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
      let preview = format!("{name}: {}", wording::clip(&text, 160));
      if addressed_to(message, me) {
         for_you.push((id, preview.clone()));
      }
      let plain = text
         .split_whitespace()
         .filter(|word| !word.contains("://"))
         .collect::<Vec<_>>()
         .join(" ");
      if plain.contains('?') && plain.len() > 8 {
         questions.push((id, preview));
      }
      for link in links_in(&text) {
         if !links.iter().any(|(_, known)| *known == link) {
            links.push((id, link));
         }
      }
      media_count += message
         .list("attachments")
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
      let line = build::row(0, Gap::Small)?;
      let words = build::column(0, Gap::Tiny)?;
      build::add(&words, build::text(preview, Lettering::Normal));
      build::add(
         &words,
         build::text(&clock::short(clock::snowflake_ms(*id)), Lettering::Quiet),
      );
      line.put(&words, None);
      let offset = u32::try_from(jumps.len()).ok()?;
      jumps.push(*id);
      build::add(
         &line,
         build::button(JUMP_BASE + offset, "Go to message", ButtonLook::Bare),
      );
      card.put(&line, None);
   }
   Some(())
}

fn build(title: &str, summary: &Summary) -> Option<(Node, screen::Shown, Vec<u64>, Vec<String>)> {
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   let intro = if summary.found_me {
      "Everything written here since your last message."
   } else {
      "You haven't written in the recent messages here, so this covers the newest 500."
   };
   build::add(&column, build::text(intro, Lettering::Quiet));
   let stats = build::row(0, Gap::Small)?;
   build::add(
      &stats,
      build::stat(
         "New messages",
         &summary.messages.len().to_string(),
         None,
         None,
      ),
   );
   build::add(
      &stats,
      build::stat("People", &summary.people.len().to_string(), None, None),
   );
   build::add(
      &stats,
      build::stat(
         "For you",
         &summary.for_you.len().to_string(),
         Some("Mentions and replies"),
         None,
      ),
   );
   build::add(
      &stats,
      build::stat("Links", &summary.links.len().to_string(), None, None),
   );
   build::add(
      &stats,
      build::stat("Files and pictures", &summary.media.to_string(), None, None),
   );
   build::add(&column, Some(stats));
   let actions = build::row(0, Gap::Small)?;
   build::add(
      &actions,
      build::button(FIRST_NEW, "Go to the first new message", ButtonLook::Main),
   );
   build::add(&column, Some(actions));
   let people = build::card(Some("Who wrote"), None)?;
   for (name, count) in summary.people.iter().take(TOP_PEOPLE) {
      build::add(
         &people,
         build::text(
            &format!("{name}: {}", wording::count(*count, "message", "messages")),
            Lettering::Normal,
         ),
      );
   }
   if summary.people.len() > TOP_PEOPLE {
      build::add(
         &people,
         build::text(
            &format!("and {} more", summary.people.len() - TOP_PEOPLE),
            Lettering::Quiet,
         ),
      );
   }
   column.put(&people, None);
   let mut jumps = Vec::new();
   if !summary.for_you.is_empty() {
      let card = build::card(Some("For you"), None)?;
      jump_rows(&card, &summary.for_you, &mut jumps)?;
      column.put(&card, None);
   }
   if !summary.questions.is_empty() {
      let card = build::card(Some("Questions"), None)?;
      jump_rows(&card, &summary.questions, &mut jumps)?;
      column.put(&card, None);
   }
   let mut links = Vec::new();
   if !summary.links.is_empty() {
      let card = build::card(Some("Links"), None)?;
      for (_, link) in summary.links.iter().rev().take(MOST_LISTED) {
         let line = build::row(0, Gap::Small)?;
         build::add(
            &line,
            build::text(&wording::clip(link, 100), Lettering::Normal),
         );
         let offset = u32::try_from(links.len()).ok()?;
         links.push(link.clone());
         build::add(
            &line,
            build::button(LINK_BASE + offset, "Open link", ButtonLook::Bare),
         );
         card.put(&line, None);
      }
      column.put(&card, None);
   }
   body.put(&column, None);
   root.put(&body, None);
   let mounted = screen::open_page(title, &root)
      .inspect_err(|err| app::warn(&format!("{PLUGIN}: page: {}", err.name())))
      .ok()?;
   Some((root, mounted, jumps, links))
}

async fn show(place: Spot) {
   let Some(channel) = place.channel else {
      screen::toast("Open a channel or chat first");
      return;
   };
   let Some(me) = app::me() else {
      screen::toast("Discord is still starting. Try again in a moment");
      return;
   };
   if BUSY.replace(true) {
      screen::toast("Still reading, one moment");
      return;
   }
   let result = history::recent(PLUGIN, channel, SCANNED).await;
   BUSY.set(false);
   let messages = match result {
      Ok(messages) => messages,
      Err(failure) => {
         screen::toast(failure.sentence());
         return;
      },
   };
   if messages.is_empty() {
      screen::toast("There are no messages here yet");
      return;
   }
   let summary = summarize(messages, me);
   if summary.messages.is_empty() {
      screen::toast("Nothing new since your last message here");
      return;
   }
   let first = summary.messages.first().and_then(history::message_id);
   let title = names::place_title(PLUGIN, channel, "Catch up").await;
   SHOWN.set(None);
   match build(&title, &summary) {
      Some((root, mounted, jumps, links)) => {
         SHOWN.set(Some(Shown {
            _mounted: mounted,
            _root: root,
            jumps,
            links,
            first,
            channel,
            guild: place.guild,
         }))
      },
      None => screen::toast("The summary could not be opened"),
   }
}

fn jump(pick: impl FnOnce(&Shown) -> Option<u64>) {
   let target = SHOWN.with_borrow(|shown| {
      let shown = shown.as_ref()?;
      Some((pick(shown)?, shown.channel, shown.guild))
   });
   match target {
      Some((id, channel, guild)) => {
         if travel::to_message(guild, channel, id).is_err() {
            screen::toast("Couldn't jump to that message");
         }
      },
      None => screen::toast("That message is no longer listed"),
   }
}

struct CatchUp;

#[velacord_sdk::plugin(
   description: "Adds a /catchup command that sums up what happened in a chat since your last message: who wrote, what was for you, questions and links",
   version: "1.0.3",
   author: "Velacord",
)]
impl Plugin for CatchUp {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         COMMAND,
         "catchup",
         "Sum up what you missed in this chat",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /catchup command: {}", err.name()))?;
      SLASH.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, Call { spot: place, .. }: Call) -> commands::Answer {
      show(place).await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if !matches!(event, Touch::Pressed) {
         if tag == PAGE_ROOT && matches!(event, Touch::Closed) {
            SHOWN.set(None);
         }
         return;
      }
      match tag {
         FIRST_NEW => jump(|shown| shown.first),
         tag if tag >= LINK_BASE => {
            let link = SHOWN.with_borrow(|shown| {
               shown
                  .as_ref()?
                  .links
                  .get(usize::try_from(tag - LINK_BASE).ok()?)
                  .cloned()
            });
            match link {
               Some(link) => {
                  if screen::open_link(&link).is_err() {
                     screen::toast("Couldn't open that link");
                  }
               },
               None => screen::toast("That link is no longer listed"),
            }
         },
         tag if tag >= JUMP_BASE => {
            jump(|shown| {
               shown
                  .jumps
                  .get(usize::try_from(tag - JUMP_BASE).ok()?)
                  .copied()
            });
         },
         _ => {},
      }
   }
}
