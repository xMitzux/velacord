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

const PLUGIN: &str = "channel-gallery";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const COPY_ALL: u32 = 3;
const OPEN_BASE: u32 = 10_000;
const JUMP_BASE: u32 = 20_000;
const COPY_BASE: u32 = 30_000;
const TILE_WIDTH: u32 = 220;
const TILE_HEIGHT: u32 = 160;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Depth {
   #[choice(value = "300", label = "Last 300 messages")]
   Short,
   #[choice(value = "1000", label = "Last 1,000 messages")]
   Medium,
   #[choice(value = "2000", label = "Last 2,000 messages")]
   Long,
}

impl Depth {
   const fn messages(self) -> usize {
      match self {
         Self::Short => 300,
         Self::Medium => 1000,
         Self::Long => 2000,
      }
   }
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "depth",
      title = "How far back to look",
      description = "More messages find older pictures but take a little longer to load",
      default = Depth::Medium
   )]
   depth:     Depth,
   #[setting(
      key = "gifs",
      title = "Include GIFs",
      description = "Show GIFs next to pictures",
      default = true
   )]
   gifs:      bool,
   #[setting(
      key = "spoilers",
      title = "Include spoiler pictures",
      description = "Pictures marked as spoilers show in the gallery without the blur",
      default = false
   )]
   spoilers:  bool,
   #[setting(
      key = "most",
      title = "Most pictures shown",
      description = "Keeps the gallery quick. Between 24 and 300",
      default = 120.0
   )]
   most:      f64,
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

fn tile(index: usize, item: &Item) -> Option<Node> {
   let cell = kit::column(0, Space::Xs)?;
   let (width, height) = kit::fit(item.width, item.height, TILE_WIDTH, TILE_HEIGHT);
   let preview = item.preview.as_deref().unwrap_or(&item.url);
   kit::add(&cell, kit::image(&media::sized(preview, width, height), width, height));
   kit::add(
      &cell,
      kit::text(&format!("{} · {}", item.author, clock::short(item.at)), TextStyle::Muted),
   );
   let tools = kit::row(0, Space::Xs)?;
   let offset = u32::try_from(index).ok()?;
   kit::add(&tools, kit::button(OPEN_BASE + offset, "Open picture", ButtonStyle::Ghost));
   kit::add(&tools, kit::button(JUMP_BASE + offset, "Go to message", ButtonStyle::Ghost));
   kit::add(&tools, kit::icon_button(COPY_BASE + offset, "Copy link", "Link"));
   cell.insert(&tools, None);
   Some(cell)
}

fn build(title: &str, items: &[Item], scanned: usize, videos: usize) -> Option<(Node, Mounted)> {
   let root = kit::column(PAGE_ROOT, Space::Md)?;
   let body = kit::scroll()?;
   let column = kit::column(0, Space::Md)?;
   let stats = kit::row(0, Space::Sm)?;
   kit::add(&stats, kit::stat("Pictures", &items.len().to_string(), None, None));
   kit::add(&stats, kit::stat("Videos", &videos.to_string(), Some("Not shown here"), None));
   kit::add(&stats, kit::stat("Messages checked", &scanned.to_string(), None, None));
   kit::add(&column, Some(stats));
   let actions = kit::row(0, Space::Sm)?;
   kit::add(&actions, kit::button(COPY_ALL, "Copy all picture links", ButtonStyle::Secondary));
   kit::add(&column, Some(actions));
   let grid = kit::grid(3)?;
   for (index, item) in items.iter().enumerate() {
      kit::add(&grid, tile(index, item));
   }
   column.insert(&grid, None);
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
      toast("The gallery is still loading");
      return;
   }
   toast("Collecting pictures…");
   let options = Options::load();
   let result = history::recent(PLUGIN, channel, options.depth.messages()).await;
   BUSY.set(false);
   let messages = match result {
      Ok(messages) => messages,
      Err(failure) => {
         toast(failure.sentence());
         return;
      },
   };
   let most = options.most.clamp(24.0, 300.0) as usize;
   let mut videos = 0;
   let mut items = Vec::new();
   for message in &messages {
      for item in media::items_in(message) {
         if item.sort == Sort::Video {
            videos += 1;
            continue;
         }
         let wanted = item.sort == Sort::Picture || (item.sort == Sort::Gif && options.gifs);
         if !wanted || (item.spoiler && !options.spoilers) {
            continue;
         }
         if items.len() < most && !items.iter().any(|known: &Item| known.url == item.url) {
            items.push(item);
         }
      }
   }
   if items.is_empty() {
      toast("No pictures found in the recent messages here");
      return;
   }
   let title = names::place_title(PLUGIN, channel, "Pictures").await;
   SHOWN.set(None);
   match build(&title, &items, messages.len(), videos) {
      Some((root, mounted)) => {
         toast(&kit::count(items.len(), "picture", "pictures"));
         SHOWN.set(Some(Shown {
            _mounted: mounted,
            _root: root,
            items,
            channel,
            guild: place.guild,
         }));
      },
      None => toast("The gallery could not be opened"),
   }
}

fn picked(tag: u32, base: u32) -> Option<(Item, u64, Option<u64>)> {
   SHOWN.with_borrow(|shown| {
      let shown = shown.as_ref()?;
      let item = shown.items.get(usize::try_from(tag - base).ok()?)?.clone();
      Some((item, shown.channel, shown.guild))
   })
}

struct ChannelGallery;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read, navigation],
   settings: Options,
   description: "Adds a /gallery command that shows the pictures of the chat you have open in one grid",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for ChannelGallery {
   async fn init() -> Result<(), String> {
      let command = register(COMMAND, "gallery", "Show the pictures shared in this chat", None)
         .map_err(|err| format!("no /gallery command: {}", err.name()))?;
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
               None => toast("The gallery is no longer open"),
            }
         },
         tag if tag >= COPY_BASE => match picked(tag, COPY_BASE) {
            Some((item, ..)) => {
               copy(&item.url);
               toast("Link copied");
            },
            None => toast("That picture is no longer listed"),
         },
         tag if tag >= JUMP_BASE => match picked(tag, JUMP_BASE) {
            Some((item, channel, guild)) => {
               if open_message(guild, channel, item.message).is_err() {
                  toast("Couldn't jump to that message");
               }
            },
            None => toast("That picture is no longer listed"),
         },
         tag if tag >= OPEN_BASE => match picked(tag, OPEN_BASE) {
            Some((item, ..)) => {
               if open_url(&item.url).is_err() {
                  toast("Couldn't open the picture");
               }
            },
            None => toast("That picture is no longer listed"),
         },
         _ => {},
      }
   }
}
