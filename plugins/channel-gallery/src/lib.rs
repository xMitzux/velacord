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

const PLUGIN: &str = "channel-gallery";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const COPY_ALL: u32 = 3;
const OPEN_BASE: u32 = 10_000;
const JUMP_BASE: u32 = 20_000;
const COPY_BASE: u32 = 30_000;
const TILE_WIDTH: u32 = 220;
const TILE_HEIGHT: u32 = 160;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Depth {
   #[offer(value = "300", label = "Last 300 messages")]
   Short,
   #[offer(value = "1000", label = "Last 1,000 messages")]
   Medium,
   #[offer(value = "2000", label = "Last 2,000 messages")]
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

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "depth",
      title = "How far back to look",
      about = "More messages find older pictures but take a little longer to load",
      usual = Depth::Medium
   )]
   depth:    Depth,
   #[option(
      key = "gifs",
      title = "Include GIFs",
      about = "Show GIFs next to pictures",
      usual = true
   )]
   gifs:     bool,
   #[option(
      key = "spoilers",
      title = "Include spoiler pictures",
      about = "Pictures marked as spoilers show in the gallery without the blur",
      usual = false
   )]
   spoilers: bool,
   #[option(
      key = "most",
      title = "Most pictures shown",
      about = "Keeps the gallery quick. Between 24 and 300",
      usual = 120.0
   )]
   most:     f64,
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

fn tile(index: usize, item: &Item) -> Option<Node> {
   let cell = build::column(0, Gap::Tiny)?;
   let (width, height) = build::fit(item.width, item.height, TILE_WIDTH, TILE_HEIGHT);
   let preview = item.preview.as_deref().unwrap_or(&item.url);
   build::add(
      &cell,
      build::picture(&media::sized(preview, width, height), width, height),
   );
   build::add(
      &cell,
      build::text(
         &format!("{} · {}", item.author, clock::short(item.at)),
         Lettering::Quiet,
      ),
   );
   let tools = build::row(0, Gap::Tiny)?;
   let offset = u32::try_from(index).ok()?;
   build::add(
      &tools,
      build::button(OPEN_BASE + offset, "Open picture", ButtonLook::Bare),
   );
   build::add(
      &tools,
      build::button(JUMP_BASE + offset, "Go to message", ButtonLook::Bare),
   );
   build::add(
      &tools,
      build::symbol(COPY_BASE + offset, "Copy link", "Link"),
   );
   cell.put(&tools, None);
   Some(cell)
}

fn build(
   title: &str,
   items: &[Item],
   scanned: usize,
   videos: usize,
) -> Option<(Node, screen::Shown)> {
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   let stats = build::row(0, Gap::Small)?;
   build::add(
      &stats,
      build::stat("Pictures", &items.len().to_string(), None, None),
   );
   build::add(
      &stats,
      build::stat("Videos", &videos.to_string(), Some("Not shown here"), None),
   );
   build::add(
      &stats,
      build::stat("Messages checked", &scanned.to_string(), None, None),
   );
   build::add(&column, Some(stats));
   let actions = build::row(0, Gap::Small)?;
   build::add(
      &actions,
      build::button(COPY_ALL, "Copy all picture links", ButtonLook::Second),
   );
   build::add(&column, Some(actions));
   let grid = build::grid(3)?;
   for (index, item) in items.iter().enumerate() {
      build::add(&grid, tile(index, item));
   }
   column.put(&grid, None);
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
      screen::toast("The gallery is still loading");
      return;
   }
   screen::toast("Collecting pictures…");
   let options = Options::load();
   let result = history::recent(PLUGIN, channel, options.depth.messages()).await;
   BUSY.set(false);
   let messages = match result {
      Ok(messages) => messages,
      Err(failure) => {
         screen::toast(failure.sentence());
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
      screen::toast("No pictures found in the recent messages here");
      return;
   }
   let title = names::place_title(PLUGIN, channel, "Pictures").await;
   SHOWN.set(None);
   match build(&title, &items, messages.len(), videos) {
      Some((root, mounted)) => {
         screen::toast(&wording::count(items.len(), "picture", "pictures"));
         SHOWN.set(Some(Shown {
            _mounted: mounted,
            _root: root,
            items,
            channel,
            guild: place.guild,
         }));
      },
      None => screen::toast("The gallery could not be opened"),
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
   options: Options,
   description: "Adds a /gallery command that shows the pictures of the chat you have open in one grid",
   version: "1.0.3",
   author: "Velacord",
)]
impl Plugin for ChannelGallery {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         COMMAND,
         "gallery",
         "Show the pictures shared in this chat",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /gallery command: {}", err.name()))?;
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
               None => screen::toast("The gallery is no longer open"),
            }
         },
         tag if tag >= COPY_BASE => {
            match picked(tag, COPY_BASE) {
               Some((item, ..)) => {
                  screen::copy(&item.url);
                  screen::toast("Link copied");
               },
               None => screen::toast("That picture is no longer listed"),
            }
         },
         tag if tag >= JUMP_BASE => {
            match picked(tag, JUMP_BASE) {
               Some((item, channel, guild)) => {
                  if travel::to_message(guild, channel, item.message).is_err() {
                     screen::toast("Couldn't jump to that message");
                  }
               },
               None => screen::toast("That picture is no longer listed"),
            }
         },
         tag if tag >= OPEN_BASE => {
            match picked(tag, OPEN_BASE) {
               Some((item, ..)) => {
                  if screen::open_link(&item.url).is_err() {
                     screen::toast("Couldn't open the picture");
                  }
               },
               None => screen::toast("That picture is no longer listed"),
            }
         },
         _ => {},
      }
   }
}
