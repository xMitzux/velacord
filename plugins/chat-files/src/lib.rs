mod clock;
mod history;
mod kit;
mod media;
mod names;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use media::{
   Item,
   Sort,
};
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
   navigation::open_message,
   types::Place,
   ui::{
      ButtonStyle,
      Mounted,
      Node,
      Space,
      TextStyle,
      copy,
      open_page,
      open_url,
      toast,
   },
};

const PLUGIN: &str = "chat-files";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const COPY_ALL: u32 = 3;
const OPEN_BASE: u32 = 10_000;
const JUMP_BASE: u32 = 20_000;
const COPY_BASE: u32 = 30_000;
const SCANNED: usize = 1000;
const MOST_ROWS: usize = 200;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "videos",
      title = "List videos too",
      description = "Show uploaded videos next to documents, archives and other files",
      default = true
   )]
   videos: bool,
   #[setting(
      key = "voice",
      title = "List voice messages too",
      description = "Show voice messages in the list",
      default = false
   )]
   voice:  bool,
}

struct Shown {
   _mounted: Mounted,
   _root:    Node,
   items:    Vec<Item>,
   channel:  u64,
   guild:    Option<u64>,
}

thread_local! {
   static SLASH: RefCell<Option<Command>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

fn wanted(item: &Item, options: &Options) -> bool {
   if item.embedded {
      return false;
   }
   match item.sort {
      Sort::Picture | Sort::Gif => false,
      Sort::Video => options.videos,
      Sort::Voice => options.voice,
      Sort::Audio | Sort::File => true,
   }
}

fn row(index: usize, item: &Item) -> Option<Node> {
   let line = kit::row(0, Space::Sm)?;
   let words = kit::column(0, Space::Xs)?;
   kit::add(&words, kit::text(&kit::clip(&item.name, 90), TextStyle::Body));
   let size = if item.size > 0 { kit::size(item.size) } else { "size unknown".to_owned() };
   kit::add(
      &words,
      kit::text(
         &format!("{} · {size} · {} · {}", item.sort.label(), item.author, clock::short(item.at)),
         TextStyle::Muted,
      ),
   );
   line.insert(&words, None);
   let offset = u32::try_from(index).ok()?;
   kit::add(&line, kit::button(OPEN_BASE + offset, "Open file", ButtonStyle::Ghost));
   kit::add(&line, kit::button(JUMP_BASE + offset, "Go to message", ButtonStyle::Ghost));
   kit::add(&line, kit::icon_button(COPY_BASE + offset, "Copy link", "Link"));
   Some(line)
}

fn build(title: &str, items: &[Item], total: usize, scanned: usize) -> Option<(Node, Mounted)> {
   let root = kit::column(PAGE_ROOT, Space::Md)?;
   let body = kit::scroll()?;
   let column = kit::column(0, Space::Md)?;
   let bytes: u64 = items.iter().map(|item| item.size).sum();
   let stats = kit::row(0, Space::Sm)?;
   kit::add(&stats, kit::stat("Files", &total.to_string(), None, None));
   kit::add(&stats, kit::stat("Total size", &kit::size(bytes), None, None));
   kit::add(&stats, kit::stat("Messages checked", &scanned.to_string(), None, None));
   kit::add(&column, Some(stats));
   let actions = kit::row(0, Space::Sm)?;
   kit::add(&actions, kit::button(COPY_ALL, "Copy all file links", ButtonStyle::Secondary));
   kit::add(&column, Some(actions));
   let list = kit::card(Some("Newest first"), None)?;
   for (index, item) in items.iter().enumerate() {
      kit::add(&list, row(index, item));
   }
   if total > items.len() {
      kit::add(&list, kit::text(&format!("and {} more", total - items.len()), TextStyle::Muted));
   }
   column.insert(&list, None);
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
      toast("The file list is still loading");
      return;
   }
   toast("Collecting files…");
   let result = history::recent(PLUGIN, channel, SCANNED).await;
   BUSY.set(false);
   let messages = match result {
      Ok(messages) => messages,
      Err(failure) => {
         toast(failure.sentence());
         return;
      },
   };
   let options = Options::load();
   let all = messages
      .iter()
      .flat_map(media::items_in)
      .filter(|item| wanted(item, &options))
      .collect::<Vec<_>>();
   if all.is_empty() {
      toast("No files found in the recent messages here");
      return;
   }
   let total = all.len();
   let items = all.into_iter().take(MOST_ROWS).collect::<Vec<_>>();
   let title = names::place_title(PLUGIN, channel, "Files").await;
   SHOWN.set(None);
   match build(&title, &items, total, messages.len()) {
      Some((root, mounted)) => {
         toast(&kit::count(total, "file", "files"));
         SHOWN.set(Some(Shown {
            _mounted: mounted,
            _root: root,
            items,
            channel,
            guild: place.guild,
         }));
      },
      None => toast("The file list could not be opened"),
   }
}

fn picked(tag: u32, base: u32) -> Option<(Item, u64, Option<u64>)> {
   SHOWN.with_borrow(|shown| {
      let shown = shown.as_ref()?;
      let item = shown.items.get(usize::try_from(tag - base).ok()?)?.clone();
      Some((item, shown.channel, shown.guild))
   })
}

struct ChatFiles;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read, navigation],
   settings: Options,
   description: "Adds a /files command that lists the documents, videos and other files shared in the chat you have open",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for ChatFiles {
   async fn init() -> Result<(), String> {
      let command = register(COMMAND, "files", "List the files shared in this chat", None)
         .map_err(|err| format!("no /files command: {}", err.name()))?;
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
         COPY_ALL => {
            let links = SHOWN.with_borrow(|shown| {
               shown
                  .as_ref()
                  .map(|shown| shown.items.iter().map(|item| item.url.clone()).collect::<Vec<_>>())
            });
            match links {
               Some(links) => {
                  copy(&links.join("\n"));
                  toast(&format!("Copied {}", kit::count(links.len(), "link", "links")));
               },
               None => toast("The file list is no longer open"),
            }
         },
         tag if tag >= COPY_BASE => match picked(tag, COPY_BASE) {
            Some((item, ..)) => {
               copy(&item.url);
               toast("Link copied");
            },
            None => toast("That file is no longer listed"),
         },
         tag if tag >= JUMP_BASE => match picked(tag, JUMP_BASE) {
            Some((item, channel, guild)) => {
               if open_message(guild, channel, item.message).is_err() {
                  toast("Couldn't jump to that message");
               }
            },
            None => toast("That file is no longer listed"),
         },
         tag if tag >= OPEN_BASE => match picked(tag, OPEN_BASE) {
            Some((item, ..)) => {
               if open_url(&item.url).is_err() {
                  toast("Couldn't open the file");
               }
            },
            None => toast("That file is no longer listed"),
         },
         _ => {},
      }
   }
}
