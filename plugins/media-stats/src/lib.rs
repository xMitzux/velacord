mod clock;
mod history;
mod kit;
mod media;
mod names;

use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::ui_handler::Event;
use media::Sort;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   log::{
      Level,
      write,
   },
   types::Place,
   ui::{
      Mounted,
      Node,
      Space,
      TextStyle,
      open_page,
      toast,
   },
};

const PLUGIN: &str = "media-stats";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const SCANNED: usize = 1000;
const TOP_PEOPLE: usize = 8;
const SORTS: [Sort; 6] = [Sort::Picture, Sort::Gif, Sort::Video, Sort::Voice, Sort::Audio, Sort::File];

#[derive(Default)]
struct Person {
   items: usize,
   bytes: u64,
}

#[derive(Default)]
struct Tally {
   messages:      usize,
   with_media:    usize,
   by_sort:       HashMap<u8, (usize, u64)>,
   people:        HashMap<String, Person>,
   extensions:    HashMap<String, usize>,
   oldest:        u64,
   newest:        u64,
   biggest:       Option<(String, u64, String)>,
}

struct Shown {
   _mounted: Mounted,
   _root:    Node,
}

thread_local! {
   static SLASH: RefCell<Option<Command>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

const fn sort_key(sort: Sort) -> u8 {
   match sort {
      Sort::Picture => 0,
      Sort::Gif => 1,
      Sort::Video => 2,
      Sort::Voice => 3,
      Sort::Audio => 4,
      Sort::File => 5,
   }
}

fn tally(messages: &[velacord::plugin::json::Value]) -> Tally {
   let mut tally = Tally {
      messages: messages.len(),
      oldest: u64::MAX,
      ..Tally::default()
   };
   for message in messages {
      let items = media::items_in(message);
      if let Some(id) = history::message_id(message) {
         let at = clock::snowflake_ms(id);
         tally.oldest = tally.oldest.min(at);
         tally.newest = tally.newest.max(at);
      }
      if items.is_empty() {
         continue;
      }
      tally.with_media += 1;
      for item in items {
         let entry = tally.by_sort.entry(sort_key(item.sort)).or_default();
         entry.0 += 1;
         entry.1 += item.size;
         let person = tally.people.entry(item.author.clone()).or_default();
         person.items += 1;
         person.bytes += item.size;
         if !item.embedded {
            let ext = item
               .name
               .rsplit_once('.')
               .map(|(_, ext)| ext.to_ascii_lowercase())
               .filter(|ext| ext.len() <= 5)
               .unwrap_or_else(|| "other".to_owned());
            *tally.extensions.entry(ext).or_default() += 1;
         }
         if tally.biggest.as_ref().is_none_or(|(_, size, _)| item.size > *size) && item.size > 0 {
            tally.biggest = Some((item.name.clone(), item.size, item.author.clone()));
         }
      }
   }
   tally
}

fn build(title: &str, tally: &Tally) -> Option<(Node, Mounted)> {
   let root = kit::column(PAGE_ROOT, Space::Md)?;
   let body = kit::scroll()?;
   let column = kit::column(0, Space::Md)?;
   let total_items: usize = tally.by_sort.values().map(|(count, _)| count).sum();
   let total_bytes: u64 = tally.by_sort.values().map(|(_, bytes)| bytes).sum();
   let stats = kit::row(0, Space::Sm)?;
   kit::add(&stats, kit::stat("Media and files", &total_items.to_string(), None, None));
   kit::add(&stats, kit::stat("Uploaded size", &kit::size(total_bytes), Some("Files sent to Discord"), None));
   kit::add(
      &stats,
      kit::stat(
         "Messages with media",
         &tally.with_media.to_string(),
         Some(&format!("of {} checked", tally.messages)),
         None,
      ),
   );
   kit::add(&column, Some(stats));
   if tally.oldest <= tally.newest {
      kit::add(
         &column,
         kit::text(
            &format!("From {} to {}.", clock::date(tally.oldest), clock::date(tally.newest)),
            TextStyle::Muted,
         ),
      );
   }
   let kinds = kit::card(Some("By kind"), None)?;
   for sort in SORTS {
      let Some((count, bytes)) = tally.by_sort.get(&sort_key(sort)) else {
         continue;
      };
      let line = if *bytes > 0 {
         format!("{}: {} · {}", sort.plural(), count, kit::size(*bytes))
      } else {
         format!("{}: {}", sort.plural(), count)
      };
      kit::add(&kinds, kit::text(&line, TextStyle::Body));
   }
   kit::add(&column, Some(kinds));
   let mut people = tally.people.iter().collect::<Vec<_>>();
   people.sort_by(|left, right| right.1.items.cmp(&left.1.items).then_with(|| left.0.cmp(right.0)));
   let sharers = kit::card(Some("Who shares the most"), None)?;
   for (name, person) in people.iter().take(TOP_PEOPLE) {
      let line = if person.bytes > 0 {
         format!("{name}: {} · {}", person.items, kit::size(person.bytes))
      } else {
         format!("{name}: {}", person.items)
      };
      kit::add(&sharers, kit::text(&line, TextStyle::Body));
   }
   kit::add(&column, Some(sharers));
   let mut extensions = tally.extensions.iter().collect::<Vec<_>>();
   extensions.sort_by(|left, right| right.1.cmp(left.1).then_with(|| left.0.cmp(right.0)));
   if !extensions.is_empty() {
      let types = kit::card(Some("File types"), None)?;
      let words = extensions
         .iter()
         .take(12)
         .map(|(ext, count)| format!(".{ext} {count}"))
         .collect::<Vec<_>>()
         .join(" · ");
      kit::add(&types, kit::text(&words, TextStyle::Body));
      kit::add(&column, Some(types));
   }
   if let Some((name, size, author)) = &tally.biggest {
      kit::add(
         &column,
         kit::text(&format!("Biggest file: {name} ({}) from {author}", kit::size(*size)), TextStyle::Muted),
      );
   }
   body.insert(&column, None);
   root.insert(&body, None);
   let mounted = open_page(title, &root)
      .inspect_err(|err| write(Level::Warn, &format!("{PLUGIN}: page: {}", err.name())))
      .ok()?;
   Some((root, mounted))
}

async fn show(place: Place) {
   let Some(channel) = place.channel else {
      toast("Open a channel or chat first");
      return;
   };
   if BUSY.replace(true) {
      toast("Still counting, one moment");
      return;
   }
   toast("Counting media…");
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
   let tally = tally(&messages);
   if tally.with_media == 0 {
      toast("No pictures, videos or files in the recent messages here");
      return;
   }
   let title = names::place_title(PLUGIN, channel, "Media").await;
   SHOWN.set(None);
   match build(&title, &tally) {
      Some((root, mounted)) => SHOWN.set(Some(Shown {
         _mounted: mounted,
         _root:    root,
      })),
      None => toast("The media page could not be opened"),
   }
}

struct MediaStats;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read],
   description: "Adds a /mediastats command that counts the pictures, videos, GIFs and files in the chat you have open and who shares the most",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for MediaStats {
   async fn init() -> Result<(), String> {
      let command = register(COMMAND, "mediastats", "Count the media shared in this chat", None)
         .map_err(|err| format!("no /mediastats command: {}", err.name()))?;
      SLASH.set(Some(command));
      Ok(())
   }

   async fn command(_tag: u32, _args: String, place: Place) -> Outcome {
      show(place).await;
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if tag == PAGE_ROOT && matches!(event, Event::Dismissed) {
         SHOWN.set(None);
      }
   }
}
