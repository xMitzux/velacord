mod clock;
mod history;
mod media;
use std::cell::RefCell;

use media::{
   Item,
   Sort,
};
use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   app,
   build,
   menus::{
      self,
      Choice,
      On,
      Row,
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

const PLUGIN: &str = "shared-by";
const MENU: u32 = 1;
const PAGE_ROOT: u32 = 2;
const COPY_LINKS: u32 = 3;
const OPEN_BASE: u32 = 10_000;
const JUMP_BASE: u32 = 20_000;
const COPY_BASE: u32 = 30_000;
const PAGES: usize = 2;
const MOST_LINKS: usize = 150;
const LONGEST_LINK: usize = 110;

#[derive(Clone)]
struct Entry {
   url:     String,
   label:   String,
   detail:  String,
   message: u64,
   channel: u64,
   picture: Option<(String, u32, u32)>,
}

struct Shown {
   _mounted: screen::Shown,
   _root:    Node,
   entries:  Vec<Entry>,
   links:    usize,
   guild:    Option<u64>,
}

thread_local! {
   static MENU_ROW: RefCell<Option<menus::Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

fn trim_link(raw: &str) -> &str {
   let mut link = raw;
   loop {
      let before = link.len();
      link = link.trim_end_matches([
         '.', ',', ';', ':', '!', '?', '*', '_', '~', '|', '`', '\'', '"', '>',
      ]);
      if link.ends_with(')') && link.matches('(').count() < link.matches(')').count() {
         link = &link[..link.len() - 1];
      }
      if link.len() == before {
         return link;
      }
   }
}

fn links_in(text: &str) -> Vec<String> {
   let mut found = Vec::new();
   let mut rest = text;
   while let Some(start) = ["https://", "http://"]
      .iter()
      .filter_map(|scheme| rest.find(scheme))
      .min()
   {
      let tail = &rest[start..];
      let end = tail
         .find(|letter: char| letter.is_whitespace() || matches!(letter, '<' | '"' | ']'))
         .unwrap_or(tail.len());
      let link = trim_link(&tail[..end]);
      if link.len() > 10 && !found.iter().any(|known| known == link) {
         found.push(link.to_owned());
      }
      rest = &tail[end.max(1)..];
   }
   found
}

fn site_of(link: &str) -> String {
   link
      .split_once("://")
      .map_or(link, |(_, rest)| rest)
      .split(['/', '?', '#'])
      .next()
      .unwrap_or("")
      .trim_start_matches("www.")
      .to_ascii_lowercase()
}

fn channel_of(message: &Tree) -> u64 {
   history::id_of(message.at("channel_id")).unwrap_or(0)
}

fn collect(
   messages: &[Tree],
   pictures: &mut Vec<Entry>,
   files: &mut Vec<Entry>,
   links: &mut Vec<Entry>,
) {
   for message in messages {
      let channel = channel_of(message);
      let Some(id) = history::message_id(message) else {
         continue;
      };
      let when = clock::short(clock::snowflake_ms(id));
      let items = media::items_in(message);
      for item in &items {
         if item.embedded && item.sort != Sort::Picture && item.sort != Sort::Gif {
            continue;
         }
         let Item {
            sort,
            url,
            preview,
            name,
            size,
            width,
            height,
            ..
         } = item.clone();
         if sort.visual() {
            if pictures.iter().any(|known| known.url == url) {
               continue;
            }
            let shown = preview.unwrap_or_else(|| url.clone());
            pictures.push(Entry {
               label: name,
               detail: when.clone(),
               url,
               message: id,
               channel,
               picture: Some((shown, width, height)),
            });
         } else if !item.embedded {
            let size = if size > 0 {
               wording::size(size)
            } else {
               String::new()
            };
            files.push(Entry {
               label: name,
               detail: [sort.label().to_owned(), size, when.clone()]
                  .into_iter()
                  .filter(|part| !part.is_empty())
                  .collect::<Vec<_>>()
                  .join(" · "),
               url,
               message: id,
               channel,
               picture: None,
            });
         }
      }
      let content = message.text("content").unwrap_or_default();
      for link in links_in(&content) {
         if links.len() >= MOST_LINKS || links.iter().any(|known| known.url == link) {
            continue;
         }
         if items
            .iter()
            .any(|item| item.sort.visual() && item.url == link)
         {
            continue;
         }
         links.push(Entry {
            label: wording::clip(&link, LONGEST_LINK),
            detail: format!("{} · {when}", site_of(&link)),
            url: link,
            message: id,
            channel,
            picture: None,
         });
      }
   }
}

fn list_row(index: usize, entry: &Entry) -> Option<Node> {
   let line = build::row(0, Gap::Small)?;
   let words = build::column(0, Gap::Tiny)?;
   build::add(&words, build::text(&entry.label, Lettering::Normal));
   build::add(&words, build::text(&entry.detail, Lettering::Quiet));
   line.put(&words, None);
   let offset = u32::try_from(index).ok()?;
   build::add(
      &line,
      build::button(OPEN_BASE + offset, "Open", ButtonLook::Bare),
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

fn picture_tile(index: usize, entry: &Entry) -> Option<Node> {
   let cell = build::column(0, Gap::Tiny)?;
   let (preview, width, height) = entry.picture.clone()?;
   let (width, height) = build::fit(width, height, 200, 150);
   build::add(
      &cell,
      build::picture(&media::sized(&preview, width, height), width, height),
   );
   build::add(&cell, build::text(&entry.detail, Lettering::Quiet));
   let tools = build::row(0, Gap::Tiny)?;
   let offset = u32::try_from(index).ok()?;
   build::add(
      &tools,
      build::button(OPEN_BASE + offset, "Open", ButtonLook::Bare),
   );
   build::add(
      &tools,
      build::button(JUMP_BASE + offset, "Go to message", ButtonLook::Bare),
   );
   cell.put(&tools, None);
   Some(cell)
}

fn build(
   title: &str,
   pictures: &[Entry],
   files: &[Entry],
   links: &[Entry],
) -> Option<(Node, screen::Shown)> {
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   let stats = build::row(0, Gap::Small)?;
   build::add(
      &stats,
      build::stat("Pictures", &pictures.len().to_string(), None, None),
   );
   build::add(
      &stats,
      build::stat("Files", &files.len().to_string(), None, None),
   );
   build::add(
      &stats,
      build::stat("Links", &links.len().to_string(), None, None),
   );
   build::add(&column, Some(stats));
   build::add(
      &column,
      build::text(
         "Found with Discord search, newest first. Very old posts may be missing.",
         Lettering::Quiet,
      ),
   );
   let mut index = 0;
   if !links.is_empty() {
      let card = build::card(Some("Links"), None)?;
      build::add(
         &card,
         build::button(COPY_LINKS, "Copy all links", ButtonLook::Second),
      );
      for entry in links {
         build::add(&card, list_row(index, entry));
         index += 1;
      }
      column.put(&card, None);
   }
   if !files.is_empty() {
      let card = build::card(Some("Files"), None)?;
      for entry in files {
         build::add(&card, list_row(index, entry));
         index += 1;
      }
      column.put(&card, None);
   }
   if !pictures.is_empty() {
      let card = build::card(Some("Pictures"), None)?;
      let grid = build::grid(3)?;
      for entry in pictures {
         build::add(&grid, picture_tile(index, entry));
         index += 1;
      }
      card.put(&grid, None);
      column.put(&card, None);
   }
   body.put(&column, None);
   root.put(&body, None);
   let mounted = screen::open_page(title, &root)
      .inspect_err(|err| app::warn(&format!("{PLUGIN}: page: {}", err.name())))
      .ok()?;
   Some((root, mounted))
}

fn display_name(user: u64, found: &[Tree]) -> String {
   found
      .iter()
      .find(|message| history::author_id(message) == Some(user))
      .map(history::author_name)
      .unwrap_or_else(|| "This person".to_owned())
}

async fn show(user: u64, place: Spot) {
   let Some(channel) = place.channel else {
      screen::toast("Open a server or chat first");
      return;
   };
   if BUSY.replace(true) {
      screen::toast("Still searching, one moment");
      return;
   }
   screen::toast("Searching what they shared…");
   let with_links = history::search(
      PLUGIN,
      place.guild,
      channel,
      &format!("author_id={user}&has=link"),
      PAGES,
   )
   .await;
   let with_files = history::search(
      PLUGIN,
      place.guild,
      channel,
      &format!("author_id={user}&has=file"),
      PAGES,
   )
   .await;
   BUSY.set(false);
   let (with_links, with_files) = match (with_links, with_files) {
      (Err(failure), Err(_)) => {
         screen::toast(failure.sentence());
         return;
      },
      (links, files) => (links.unwrap_or_default(), files.unwrap_or_default()),
   };
   let mut all = with_links;
   for message in with_files {
      let id = history::message_id(&message);
      if !all.iter().any(|known| history::message_id(known) == id) {
         all.push(message);
      }
   }
   all.sort_by_key(|message| std::cmp::Reverse(history::message_id(message).unwrap_or(0)));
   let (mut pictures, mut files, mut links) = (Vec::new(), Vec::new(), Vec::new());
   collect(&all, &mut pictures, &mut files, &mut links);
   let scope = if place.guild.is_some() {
      "this server"
   } else {
      "this chat"
   };
   if pictures.is_empty() && files.is_empty() && links.is_empty() {
      screen::toast(&format!("Nothing shared by them found in {scope}"));
      return;
   }
   let name = display_name(user, &all);
   let title = format!("Shared by {name} in {scope}");
   SHOWN.set(None);
   let mut entries = links.clone();
   entries.extend(files.iter().cloned());
   entries.extend(pictures.iter().cloned());
   match build(&title, &pictures, &files, &links) {
      Some((root, mounted)) => {
         SHOWN.set(Some(Shown {
            _mounted: mounted,
            _root: root,
            entries,
            links: links.len(),
            guild: place.guild,
         }))
      },
      None => screen::toast("The page could not be opened"),
   }
}

fn picked(tag: u32, base: u32) -> Option<(Entry, Option<u64>)> {
   SHOWN.with_borrow(|shown| {
      let shown = shown.as_ref()?;
      let entry = shown
         .entries
         .get(usize::try_from(tag - base).ok()?)?
         .clone();
      Some((entry, shown.guild))
   })
}

struct SharedBy;

#[velacord_sdk::plugin(
   description: "Adds a Shared by them row to people's menu that lists the links, files and pictures they posted in the server or chat you have open",
   warning: "Opens the link you click in your browser",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SharedBy {
   async fn start() -> Result<(), String> {
      let row = menus::add(MENU, On::Person, &Row {
         face:       Choice {
            label:  "Shared by them".to_owned(),
            icon:   Some(Icon::Named("Attachment".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      })
      .map_err(|err| format!("no menu row: {}", err.name()))?;
      MENU_ROW.set(Some(row));
      Ok(())
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      show(id, screen::here()).await;
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if !matches!(event, Touch::Pressed) {
         if tag == PAGE_ROOT && matches!(event, Touch::Closed) {
            SHOWN.set(None);
         }
         return;
      }
      match tag {
         COPY_LINKS => {
            let links = SHOWN.with_borrow(|shown| {
               shown.as_ref().map(|shown| {
                  shown
                     .entries
                     .iter()
                     .take(shown.links)
                     .map(|entry| entry.url.clone())
                     .collect::<Vec<_>>()
               })
            });
            match links {
               Some(links) if !links.is_empty() => {
                  screen::copy(&links.join("\n"));
                  screen::toast(&format!(
                     "Copied {}",
                     wording::count(links.len(), "link", "links")
                  ));
               },
               Some(_) => screen::toast("There are no links on this page"),
               None => screen::toast("The page is no longer open"),
            }
         },
         tag if tag >= COPY_BASE => {
            match picked(tag, COPY_BASE) {
               Some((entry, _)) => {
                  screen::copy(&entry.url);
                  screen::toast("Link copied");
               },
               None => screen::toast("That entry is no longer listed"),
            }
         },
         tag if tag >= JUMP_BASE => {
            match picked(tag, JUMP_BASE) {
               Some((entry, guild)) => {
                  if entry.channel == 0
                     || travel::to_message(guild, entry.channel, entry.message).is_err()
                  {
                     screen::toast("Couldn't jump to that message");
                  }
               },
               None => screen::toast("That entry is no longer listed"),
            }
         },
         tag if tag >= OPEN_BASE => {
            match picked(tag, OPEN_BASE) {
               Some((entry, _)) => {
                  if screen::open_link(&entry.url).is_err() {
                     screen::toast("Couldn't open that link");
                  }
               },
               None => screen::toast("That entry is no longer listed"),
            }
         },
         _ => {},
      }
   }
}
