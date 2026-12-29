mod clock;
mod history;
mod media;
mod names;
use std::{
   cell::RefCell,
   collections::HashMap,
};

use media::Sort;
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
   view::{
      Gap,
      Lettering,
      Node,
      Touch,
   },
   wording,
};

const PLUGIN: &str = "media-stats";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const SCANNED: usize = 1000;
const TOP_PEOPLE: usize = 8;
const SORTS: [Sort; 6] = [
   Sort::Picture,
   Sort::Gif,
   Sort::Video,
   Sort::Voice,
   Sort::Audio,
   Sort::File,
];

#[derive(Default)]
struct Person {
   items: usize,
   bytes: u64,
}

#[derive(Default)]
struct Tally {
   messages:   usize,
   with_media: usize,
   by_sort:    HashMap<u8, (usize, u64)>,
   people:     HashMap<String, Person>,
   extensions: HashMap<String, usize>,
   oldest:     u64,
   newest:     u64,
   biggest:    Option<(String, u64, String)>,
}

struct Shown {
   _mounted: screen::Shown,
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

fn tally(messages: &[Tree]) -> Tally {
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
         if tally
            .biggest
            .as_ref()
            .is_none_or(|(_, size, _)| item.size > *size)
            && item.size > 0
         {
            tally.biggest = Some((item.name.clone(), item.size, item.author.clone()));
         }
      }
   }
   tally
}

fn build(title: &str, tally: &Tally) -> Option<(Node, screen::Shown)> {
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   let total_items: usize = tally.by_sort.values().map(|(count, _)| count).sum();
   let total_bytes: u64 = tally.by_sort.values().map(|(_, bytes)| bytes).sum();
   let stats = build::row(0, Gap::Small)?;
   build::add(
      &stats,
      build::stat("Media and files", &total_items.to_string(), None, None),
   );
   build::add(
      &stats,
      build::stat(
         "Uploaded size",
         &wording::size(total_bytes),
         Some("Files sent to Discord"),
         None,
      ),
   );
   build::add(
      &stats,
      build::stat(
         "Messages with media",
         &tally.with_media.to_string(),
         Some(&format!("of {} checked", tally.messages)),
         None,
      ),
   );
   build::add(&column, Some(stats));
   if tally.oldest <= tally.newest {
      build::add(
         &column,
         build::text(
            &format!(
               "From {} to {}.",
               clock::date(tally.oldest),
               clock::date(tally.newest)
            ),
            Lettering::Quiet,
         ),
      );
   }
   let kinds = build::card(Some("By kind"), None)?;
   for sort in SORTS {
      let Some((count, bytes)) = tally.by_sort.get(&sort_key(sort)) else {
         continue;
      };
      let line = if *bytes > 0 {
         format!("{}: {} · {}", sort.plural(), count, wording::size(*bytes))
      } else {
         format!("{}: {}", sort.plural(), count)
      };
      build::add(&kinds, build::text(&line, Lettering::Normal));
   }
   build::add(&column, Some(kinds));
   let mut people = tally.people.iter().collect::<Vec<_>>();
   people.sort_by(|left, right| {
      right
         .1
         .items
         .cmp(&left.1.items)
         .then_with(|| left.0.cmp(right.0))
   });
   let sharers = build::card(Some("Who shares the most"), None)?;
   for (name, person) in people.iter().take(TOP_PEOPLE) {
      let line = if person.bytes > 0 {
         format!("{name}: {} · {}", person.items, wording::size(person.bytes))
      } else {
         format!("{name}: {}", person.items)
      };
      build::add(&sharers, build::text(&line, Lettering::Normal));
   }
   build::add(&column, Some(sharers));
   let mut extensions = tally.extensions.iter().collect::<Vec<_>>();
   extensions.sort_by(|left, right| right.1.cmp(left.1).then_with(|| left.0.cmp(right.0)));
   if !extensions.is_empty() {
      let types = build::card(Some("File types"), None)?;
      let words = extensions
         .iter()
         .take(12)
         .map(|(ext, count)| format!(".{ext} {count}"))
         .collect::<Vec<_>>()
         .join(" · ");
      build::add(&types, build::text(&words, Lettering::Normal));
      build::add(&column, Some(types));
   }
   if let Some((name, size, author)) = &tally.biggest {
      build::add(
         &column,
         build::text(
            &format!(
               "Biggest file: {name} ({}) from {author}",
               wording::size(*size)
            ),
            Lettering::Quiet,
         ),
      );
   }
   body.put(&column, None);
   root.put(&body, None);
   let mounted = screen::open_page(title, &root)
      .inspect_err(|err| app::warn(&format!("{PLUGIN}: page: {}", err.name())))
      .ok()?;
   Some((root, mounted))
}

async fn show(place: Spot) {
   let Some(channel) = place.channel else {
      screen::toast("Open a channel or chat first");
      return;
   };
   if BUSY.replace(true) {
      screen::toast("Still counting, one moment");
      return;
   }
   screen::toast("Counting media…");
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
   let tally = tally(&messages);
   if tally.with_media == 0 {
      screen::toast("No pictures, videos or files in the recent messages here");
      return;
   }
   let title = names::place_title(PLUGIN, channel, "Media").await;
   SHOWN.set(None);
   match build(&title, &tally) {
      Some((root, mounted)) => {
         SHOWN.set(Some(Shown {
            _mounted: mounted,
            _root:    root,
         }))
      },
      None => screen::toast("The media page could not be opened"),
   }
}

struct MediaStats;

#[velacord_sdk::plugin(
   description: "Adds a /mediastats command that counts the pictures, videos, GIFs and files in the chat you have open and who shares the most",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for MediaStats {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         COMMAND,
         "mediastats",
         "Count the media shared in this chat",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /mediastats command: {}", err.name()))?;
      SLASH.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, Call { spot: place, .. }: Call) -> commands::Answer {
      show(place).await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if tag == PAGE_ROOT && matches!(event, Touch::Closed) {
         SHOWN.set(None);
      }
   }
}
