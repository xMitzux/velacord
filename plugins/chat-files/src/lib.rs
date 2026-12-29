mod clock;
mod history;
mod media;
mod names;
use std::cell::RefCell;

use media::{
   Item,
   Sort,
};
use velacord_sdk::{
   Spot,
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

const PLUGIN: &str = "chat-files";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const COPY_ALL: u32 = 3;
const OPEN_BASE: u32 = 10_000;
const JUMP_BASE: u32 = 20_000;
const COPY_BASE: u32 = 30_000;
const SCANNED: usize = 1000;
const MOST_ROWS: usize = 200;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "videos",
      title = "List videos too",
      about = "Show uploaded videos next to documents, archives and other files",
      usual = true
   )]
   videos: bool,
   #[option(
      key = "voice",
      title = "List voice messages too",
      about = "Show voice messages in the list",
      usual = false
   )]
   voice:  bool,
}

struct Shown {
   _mounted: screen::Shown,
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
   let line = build::row(0, Gap::Small)?;
   let words = build::column(0, Gap::Tiny)?;
   build::add(
      &words,
      build::text(&wording::clip(&item.name, 90), Lettering::Normal),
   );
   let size = if item.size > 0 {
      wording::size(item.size)
   } else {
      "size unknown".to_owned()
   };
   build::add(
      &words,
      build::text(
         &format!(
            "{} · {size} · {} · {}",
            item.sort.label(),
            item.author,
            clock::short(item.at)
         ),
         Lettering::Quiet,
      ),
   );
   line.put(&words, None);
   let offset = u32::try_from(index).ok()?;
   build::add(
      &line,
      build::button(OPEN_BASE + offset, "Open file", ButtonLook::Bare),
   );
   build::add(
      &line,
      build::button(JUMP_BASE + offset, "Go to message", ButtonLook::Bare),
   );
   build::add(
      &line,
      build::symbol(COPY_BASE + offset, "Copy link", "Link"),
   );
   Some(line)
}

fn build(
   title: &str,
   items: &[Item],
   total: usize,
   scanned: usize,
) -> Option<(Node, screen::Shown)> {
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   let bytes: u64 = items.iter().map(|item| item.size).sum();
   let stats = build::row(0, Gap::Small)?;
   build::add(&stats, build::stat("Files", &total.to_string(), None, None));
   build::add(
      &stats,
      build::stat("Total size", &wording::size(bytes), None, None),
   );
   build::add(
      &stats,
      build::stat("Messages checked", &scanned.to_string(), None, None),
   );
   build::add(&column, Some(stats));
   let actions = build::row(0, Gap::Small)?;
   build::add(
      &actions,
      build::button(COPY_ALL, "Copy all file links", ButtonLook::Second),
   );
   build::add(&column, Some(actions));
   let list = build::card(Some("Newest first"), None)?;
   for (index, item) in items.iter().enumerate() {
      build::add(&list, row(index, item));
   }
   if total > items.len() {
      build::add(
         &list,
         build::text(
            &format!("and {} more", total - items.len()),
            Lettering::Quiet,
         ),
      );
   }
   column.put(&list, None);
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
      screen::toast("The file list is still loading");
      return;
   }
   screen::toast("Collecting files…");
   let result = history::recent(PLUGIN, channel, SCANNED).await;
   BUSY.set(false);
   let messages = match result {
      Ok(messages) => messages,
      Err(failure) => {
         screen::toast(failure.sentence());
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
      screen::toast("No files found in the recent messages here");
      return;
   }
   let total = all.len();
   let items = all.into_iter().take(MOST_ROWS).collect::<Vec<_>>();
   let title = names::place_title(PLUGIN, channel, "Files").await;
   SHOWN.set(None);
   match build(&title, &items, total, messages.len()) {
      Some((root, mounted)) => {
         screen::toast(&wording::count(total, "file", "files"));
         SHOWN.set(Some(Shown {
            _mounted: mounted,
            _root: root,
            items,
            channel,
            guild: place.guild,
         }));
      },
      None => screen::toast("The file list could not be opened"),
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
   options: Options,
   description: "Adds a /files command that lists the documents, videos and other files shared in the chat you have open",
   version: "1.0.3",
   author: "Velacord",
)]
impl Plugin for ChatFiles {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         COMMAND,
         "files",
         "List the files shared in this chat",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /files command: {}", err.name()))?;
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
         COPY_ALL => {
            let links = SHOWN.with_borrow(|shown| {
               shown.as_ref().map(|shown| {
                  shown
                     .items
                     .iter()
                     .map(|item| item.url.clone())
                     .collect::<Vec<_>>()
               })
            });
            match links {
               Some(links) => {
                  screen::copy(&links.join("\n"));
                  screen::toast(&format!(
                     "Copied {}",
                     wording::count(links.len(), "link", "links")
                  ));
               },
               None => screen::toast("The file list is no longer open"),
            }
         },
         tag if tag >= COPY_BASE => {
            match picked(tag, COPY_BASE) {
               Some((item, ..)) => {
                  screen::copy(&item.url);
                  screen::toast("Link copied");
               },
               None => screen::toast("That file is no longer listed"),
            }
         },
         tag if tag >= JUMP_BASE => {
            match picked(tag, JUMP_BASE) {
               Some((item, channel, guild)) => {
                  if travel::to_message(guild, channel, item.message).is_err() {
                     screen::toast("Couldn't jump to that message");
                  }
               },
               None => screen::toast("That file is no longer listed"),
            }
         },
         tag if tag >= OPEN_BASE => {
            match picked(tag, OPEN_BASE) {
               Some((item, ..)) => {
                  if screen::open_link(&item.url).is_err() {
                     screen::toast("Couldn't open the file");
                  }
               },
               None => screen::toast("That file is no longer listed"),
            }
         },
         _ => {},
      }
   }
}
