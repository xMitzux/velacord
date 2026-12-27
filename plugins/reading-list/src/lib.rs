mod clock;
mod kit;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   entities::Message,
   host::now,
   json::Value,
   log::{
      Level,
      write,
   },
   navigation::open_message,
   storage,
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      ButtonStyle,
      Choice,
      MessageAction,
      Mounted,
      Node,
      Space,
      TextStyle,
      add_message_action,
      copy,
      open_page,
      open_url,
      toast,
   },
};

const PLUGIN: &str = "reading-list";
const KEY: &str = "links";
const ACTION: u32 = 1;
const COMMAND: u32 = 2;
const PAGE_ROOT: u32 = 3;
const COPY_ALL: u32 = 4;
const OPEN_BASE: u32 = 10_000;
const DONE_BASE: u32 = 20_000;
const JUMP_BASE: u32 = 30_000;
const MOST_KEPT: usize = 300;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "doneOnOpen",
      title = "Take a link off the list when you open it",
      description = "When off, links stay until you press Done",
      default = false
   )]
   done_on_open: bool,
}

#[derive(Clone)]
struct Link {
   url:     String,
   title:   String,
   author:  String,
   message: u64,
   channel: u64,
   guild:   Option<u64>,
   added:   u64,
}

#[derive(Default)]
struct State {
   links:   Vec<Link>,
   action:  Option<Action>,
   command: Option<Command>,
   page:    Option<(Mounted, Node)>,
   shown:   Vec<String>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn quoted(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         _ => " ".to_owned(),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

fn load() -> Vec<Link> {
   let Some(list) = storage::get(KEY).and_then(|text| Value::parse(&text)) else {
      return Vec::new();
   };
   list
      .items()
      .iter()
      .filter_map(|item| {
         let text = |key: &str| item.get(key).and_then(|value| value.text()).unwrap_or_default();
         Some(Link {
            url:     item.get("url")?.text()?,
            title:   text("title"),
            author:  text("author"),
            message: id_of(item.get("message")).unwrap_or(0),
            channel: id_of(item.get("channel")).unwrap_or(0),
            guild:   id_of(item.get("guild")).filter(|guild| *guild != 0),
            added:   id_of(item.get("added")).unwrap_or(0),
         })
      })
      .collect()
}

fn save(links: &[Link]) -> bool {
   let items = links
      .iter()
      .map(|link| {
         format!(
            "{{\"url\":{},\"title\":{},\"author\":{},\"message\":\"{}\",\"channel\":\"{}\",\"guild\":\"{}\",\"added\":{}}}",
            quoted(&link.url),
            quoted(&link.title),
            quoted(&link.author),
            link.message,
            link.channel,
            link.guild.unwrap_or(0),
            link.added
         )
      })
      .collect::<Vec<_>>();
   match storage::set(KEY, &format!("[{}]", items.join(","))) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: saving: {err:?}"));
         false
      },
   }
}

fn links_in(text: &str) -> Vec<String> {
   let mut found: Vec<String> = Vec::new();
   for word in text.split_whitespace() {
      let Some(start) = word.find("https://").or_else(|| word.find("http://")) else {
         continue;
      };
      let link = word[start..]
         .trim_end_matches(['.', ',', ')', '>', '!', '?', '*', '_', '|', ']', '"', '\''])
         .to_owned();
      if link.len() > 10 && !found.contains(&link) {
         found.push(link);
      }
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

fn title_for(message: &Message, link: &str) -> String {
   message
      .embeds()
      .iter()
      .find_map(|embed| {
         let url = embed.url()?;
         if url != link && !url.starts_with(link) && !link.starts_with(&url) {
            return None;
         }
         embed.title().filter(|title| !title.is_empty())
      })
      .unwrap_or_default()
}

fn author_of(message: &Message) -> String {
   message
      .json()
      .get("author")
      .and_then(|author| {
         ["global_name", "username"]
            .iter()
            .find_map(|key| author.get(key)?.text().filter(|name| !name.is_empty()))
      })
      .unwrap_or_else(|| "Someone".to_owned())
}

fn add(message: &Message) {
   let found = links_in(&message.content().unwrap_or_default());
   if found.is_empty() {
      toast("This message has no links");
      return;
   }
   let (Some(id), Some(channel)) = (message.id(), message.channel()) else {
      toast("This message can't be saved yet");
      return;
   };
   let author = author_of(message);
   let at = now();
   let outcome = STATE.with_borrow_mut(|state| {
      let mut added = 0;
      for url in &found {
         if state.links.iter().any(|known| known.url == *url) {
            continue;
         }
         state.links.insert(0, Link {
            title: title_for(message, url),
            url: url.clone(),
            author: author.clone(),
            message: id,
            channel,
            guild: message.guild(),
            added: at,
         });
         added += 1;
      }
      state.links.truncate(MOST_KEPT);
      (added, added == 0 || save(&state.links))
   });
   match outcome {
      (0, _) => toast("Already on your reading list"),
      (_, false) => toast("Couldn't save your reading list"),
      (1, true) => toast("Added to your reading list"),
      (count, true) => toast(&format!("Added {count} links to your reading list")),
   }
}

fn open() {
   let links = STATE.with_borrow_mut(|state| {
      state.page = None;
      state.links.clone()
   });
   if links.is_empty() {
      toast("Your reading list is empty. Use Read later on a message with a link");
      return;
   }
   let built = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let body = kit::scroll()?;
      let column = kit::column(0, Space::Md)?;
      let actions = kit::row(0, Space::Sm)?;
      kit::add(&actions, kit::button(COPY_ALL, "Copy all links", ButtonStyle::Secondary));
      column.insert(&actions, None);
      let card = kit::card(Some(&kit::count(links.len(), "link to read", "links to read")), None)?;
      for (index, link) in links.iter().enumerate() {
         let offset = u32::try_from(index).ok()?;
         let line = kit::row(0, Space::Sm)?;
         let words = kit::column(0, Space::Xs)?;
         let headline = if link.title.is_empty() { kit::clip(&link.url, 100) } else { kit::clip(&link.title, 100) };
         kit::add(&words, kit::text(&headline, TextStyle::Body));
         kit::add(
            &words,
            kit::text(
               &format!("{} · from {} · saved {}", site_of(&link.url), link.author, clock::short(link.added)),
               TextStyle::Muted,
            ),
         );
         line.insert(&words, None);
         kit::add(&line, kit::button(OPEN_BASE + offset, "Open", ButtonStyle::Primary));
         kit::add(&line, kit::button(DONE_BASE + offset, "Done", ButtonStyle::Secondary));
         if link.channel != 0 {
            kit::add(&line, kit::button(JUMP_BASE + offset, "Go to message", ButtonStyle::Ghost));
         }
         card.insert(&line, None);
      }
      column.insert(&card, None);
      body.insert(&column, None);
      root.insert(&body, None);
      Some(root)
   })();
   let Some(root) = built else {
      toast("Your reading list could not be opened");
      return;
   };
   match open_page("Reading list", &root) {
      Ok(mounted) => STATE.with_borrow_mut(|state| {
         state.shown = links.iter().map(|link| link.url.clone()).collect();
         state.page = Some((mounted, root));
      }),
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: page: {}", err.name()));
         toast("Your reading list could not be opened");
      },
   }
}

fn picked(tag: u32, base: u32) -> Option<Link> {
   STATE.with_borrow(|state| {
      let url = state.shown.get(usize::try_from(tag - base).ok()?)?;
      state.links.iter().find(|link| link.url == *url).cloned()
   })
}

fn finish(url: &str) -> usize {
   STATE.with_borrow_mut(|state| {
      state.links.retain(|link| link.url != url);
      if !save(&state.links) {
         toast("Couldn't save your reading list");
      }
      state.links.len()
   })
}

struct ReadingList;

#[velacord_sdk::plugin(
   grants: [navigation, http],
   warning: "Saves the links you add, with the sender's name and the message and channel IDs, on this PC. Opens a saved link in your browser when you press Open. It contacts no site by itself",
   settings: Options,
   description: "Adds Read later to messages with links and keeps them on a reading list you open with /readinglist",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReadingList {
   async fn init() -> Result<(), String> {
      let links = load();
      let action = add_message_action(ACTION, &MessageAction {
         row:         Choice {
            label:  "Read later".to_owned(),
            icon:   Some(Icon::Mana("Bookmark".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      let command = register(COMMAND, "readinglist", "Show the links you saved for later", None)
         .inspect_err(|err| write(Level::Info, &format!("{PLUGIN}: no command: {}", err.name())))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.links = links;
         state.action = Some(action);
         state.command = command;
      });
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      message.content().is_some_and(|text| text.contains("http://") || text.contains("https://"))
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      add(message);
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open();
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if !matches!(event, Event::Press) {
         if tag == PAGE_ROOT && matches!(event, Event::Dismissed) {
            STATE.with_borrow_mut(|state| state.page = None);
         }
         return;
      }
      match tag {
         COPY_ALL => {
            let links = STATE.with_borrow(|state| state.links.iter().map(|link| link.url.clone()).collect::<Vec<_>>());
            copy(&links.join("\n"));
            toast(&format!("Copied {}", kit::count(links.len(), "link", "links")));
         },
         tag if tag >= JUMP_BASE => match picked(tag, JUMP_BASE) {
            Some(link) => {
               if open_message(link.guild, link.channel, link.message).is_err() {
                  toast("Couldn't jump to that message");
               }
            },
            None => toast("That link is no longer listed"),
         },
         tag if tag >= DONE_BASE => match picked(tag, DONE_BASE) {
            Some(link) => {
               let left = finish(&link.url);
               toast("Done");
               if left == 0 {
                  STATE.with_borrow_mut(|state| state.page = None);
               } else {
                  open();
               }
            },
            None => toast("That link is no longer listed"),
         },
         tag if tag >= OPEN_BASE => match picked(tag, OPEN_BASE) {
            Some(link) => {
               if open_url(&link.url).is_err() {
                  toast("Couldn't open that link");
                  return;
               }
               if Options::load().done_on_open {
                  let left = finish(&link.url);
                  if left == 0 {
                     STATE.with_borrow_mut(|state| state.page = None);
                  } else {
                     open();
                  }
               }
            },
            None => toast("That link is no longer listed"),
         },
         _ => {},
      }
   }
}
