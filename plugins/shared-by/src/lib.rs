mod clock;
mod history;
mod kit;
mod media;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use media::{
   Item,
   Sort,
};
use velacord::plugin::{
   json::Value,
   log::{
      Level,
      write,
   },
   navigation::open_message,
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      ButtonStyle,
      Choice,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Space,
      TextStyle,
      add_menu_action,
      copy,
      current_place,
      open_page,
      open_url,
      toast,
   },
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
   _mounted: Mounted,
   _root:    Node,
   entries:  Vec<Entry>,
   links:    usize,
   guild:    Option<u64>,
}

thread_local! {
   static MENU_ROW: RefCell<Option<Action>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

fn trim_link(raw: &str) -> &str {
   let mut link = raw;
   loop {
      let before = link.len();
      link = link.trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_', '~', '|', '`', '\'', '"', '>']);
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
   while let Some(start) = ["https://", "http://"].iter().filter_map(|scheme| rest.find(scheme)).min() {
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

fn channel_of(message: &Value) -> u64 {
   history::id_of(message.get("channel_id")).unwrap_or(0)
}

fn collect(messages: &[Value], pictures: &mut Vec<Entry>, files: &mut Vec<Entry>, links: &mut Vec<Entry>) {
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
            let size = if size > 0 { kit::size(size) } else { String::new() };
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
      let content = message.get("content").and_then(|content| content.text()).unwrap_or_default();
      for link in links_in(&content) {
         if links.len() >= MOST_LINKS || links.iter().any(|known| known.url == link) {
            continue;
         }
         if items.iter().any(|item| item.sort.visual() && item.url == link) {
            continue;
         }
         links.push(Entry {
            label: kit::clip(&link, LONGEST_LINK),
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
   let line = kit::row(0, Space::Sm)?;
   let words = kit::column(0, Space::Xs)?;
   kit::add(&words, kit::text(&entry.label, TextStyle::Body));
   kit::add(&words, kit::text(&entry.detail, TextStyle::Muted));
   line.insert(&words, None);
   let offset = u32::try_from(index).ok()?;
   kit::add(&line, kit::button(OPEN_BASE + offset, "Open", ButtonStyle::Ghost));
   kit::add(&line, kit::button(JUMP_BASE + offset, "Go to message", ButtonStyle::Ghost));
   kit::add(&line, kit::icon_button(COPY_BASE + offset, "Copy link", "Link"));
   Some(line)
}

fn picture_tile(index: usize, entry: &Entry) -> Option<Node> {
   let cell = kit::column(0, Space::Xs)?;
   let (preview, width, height) = entry.picture.clone()?;
   let (width, height) = kit::fit(width, height, 200, 150);
   kit::add(&cell, kit::image(&media::sized(&preview, width, height), width, height));
   kit::add(&cell, kit::text(&entry.detail, TextStyle::Muted));
   let tools = kit::row(0, Space::Xs)?;
   let offset = u32::try_from(index).ok()?;
   kit::add(&tools, kit::button(OPEN_BASE + offset, "Open", ButtonStyle::Ghost));
   kit::add(&tools, kit::button(JUMP_BASE + offset, "Go to message", ButtonStyle::Ghost));
   cell.insert(&tools, None);
   Some(cell)
}

fn build(title: &str, pictures: &[Entry], files: &[Entry], links: &[Entry]) -> Option<(Node, Mounted)> {
   let root = kit::column(PAGE_ROOT, Space::Md)?;
   let body = kit::scroll()?;
   let column = kit::column(0, Space::Md)?;
   let stats = kit::row(0, Space::Sm)?;
   kit::add(&stats, kit::stat("Pictures", &pictures.len().to_string(), None, None));
   kit::add(&stats, kit::stat("Files", &files.len().to_string(), None, None));
   kit::add(&stats, kit::stat("Links", &links.len().to_string(), None, None));
   kit::add(&column, Some(stats));
   kit::add(
      &column,
      kit::text("Found with Discord search, newest first. Very old posts may be missing.", TextStyle::Muted),
   );
   let mut index = 0;
   if !links.is_empty() {
      let card = kit::card(Some("Links"), None)?;
      kit::add(&card, kit::button(COPY_LINKS, "Copy all links", ButtonStyle::Secondary));
      for entry in links {
         kit::add(&card, list_row(index, entry));
         index += 1;
      }
      column.insert(&card, None);
   }
   if !files.is_empty() {
      let card = kit::card(Some("Files"), None)?;
      for entry in files {
         kit::add(&card, list_row(index, entry));
         index += 1;
      }
      column.insert(&card, None);
   }
   if !pictures.is_empty() {
      let card = kit::card(Some("Pictures"), None)?;
      let grid = kit::grid(3)?;
      for entry in pictures {
         kit::add(&grid, picture_tile(index, entry));
         index += 1;
      }
      card.insert(&grid, None);
      column.insert(&card, None);
   }
   body.insert(&column, None);
   root.insert(&body, None);
   let mounted = open_page(title, &root)
      .inspect_err(|err| write(Level::Warn, &format!("{PLUGIN}: page: {}", err.name())))
      .ok()?;
   Some((root, mounted))
}

fn display_name(user: u64, found: &[Value]) -> String {
   found
      .iter()
      .find(|message| history::author_id(message) == Some(user))
      .map(history::author_name)
      .unwrap_or_else(|| "This person".to_owned())
}

async fn show(user: u64, place: Place) {
   let Some(channel) = place.channel else {
      toast("Open a server or chat first");
      return;
   };
   if BUSY.replace(true) {
      toast("Still searching, one moment");
      return;
   }
   toast("Searching what they shared…");
   let with_links = history::search(PLUGIN, place.guild, channel, &format!("author_id={user}&has=link"), PAGES).await;
   let with_files = history::search(PLUGIN, place.guild, channel, &format!("author_id={user}&has=file"), PAGES).await;
   BUSY.set(false);
   let (with_links, with_files) = match (with_links, with_files) {
      (Err(failure), Err(_)) => {
         toast(failure.sentence());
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
   let scope = if place.guild.is_some() { "this server" } else { "this chat" };
   if pictures.is_empty() && files.is_empty() && links.is_empty() {
      toast(&format!("Nothing shared by them found in {scope}"));
      return;
   }
   let name = display_name(user, &all);
   let title = format!("Shared by {name} in {scope}");
   SHOWN.set(None);
   let mut entries = links.clone();
   entries.extend(files.iter().cloned());
   entries.extend(pictures.iter().cloned());
   match build(&title, &pictures, &files, &links) {
      Some((root, mounted)) => SHOWN.set(Some(Shown {
         _mounted: mounted,
         _root: root,
         entries,
         links: links.len(),
         guild: place.guild,
      })),
      None => toast("The page could not be opened"),
   }
}

fn picked(tag: u32, base: u32) -> Option<(Entry, Option<u64>)> {
   SHOWN.with_borrow(|shown| {
      let shown = shown.as_ref()?;
      let entry = shown.entries.get(usize::try_from(tag - base).ok()?)?.clone();
      Some((entry, shown.guild))
   })
}

struct SharedBy;

#[velacord_sdk::plugin(
   grants: [discord_read, navigation],
   description: "Adds a Shared by them row to people's menu that lists the links, files and pictures they posted in the server or chat you have open",
   warning: "Opens the link you click in your browser",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SharedBy {
   async fn init() -> Result<(), String> {
      let row = add_menu_action(MENU, MenuTarget::User, &MenuAction {
         row:         Choice {
            label:  "Shared by them".to_owned(),
            icon:   Some(Icon::Mana("Attachment".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      })
      .map_err(|err| format!("no menu row: {}", err.name()))?;
      MENU_ROW.set(Some(row));
      Ok(())
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      show(id, current_place()).await;
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if !matches!(event, Event::Press) {
         if tag == PAGE_ROOT && matches!(event, Event::Dismissed) {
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
                  copy(&links.join("\n"));
                  toast(&format!("Copied {}", kit::count(links.len(), "link", "links")));
               },
               Some(_) => toast("There are no links on this page"),
               None => toast("The page is no longer open"),
            }
         },
         tag if tag >= COPY_BASE => match picked(tag, COPY_BASE) {
            Some((entry, _)) => {
               copy(&entry.url);
               toast("Link copied");
            },
            None => toast("That entry is no longer listed"),
         },
         tag if tag >= JUMP_BASE => match picked(tag, JUMP_BASE) {
            Some((entry, guild)) => {
               if entry.channel == 0 || open_message(guild, entry.channel, entry.message).is_err() {
                  toast("Couldn't jump to that message");
               }
            },
            None => toast("That entry is no longer listed"),
         },
         tag if tag >= OPEN_BASE => match picked(tag, OPEN_BASE) {
            Some((entry, _)) => {
               if open_url(&entry.url).is_err() {
                  toast("Couldn't open that link");
               }
            },
            None => toast("That entry is no longer listed"),
         },
         _ => {},
      }
   }
}
