mod clock;
use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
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
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen::{
      self,
      Shown,
   },
   store,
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

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "doneOnOpen",
      title = "Take a link off the list when you open it",
      about = "When off, links stay until you press Done",
      usual = false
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
   action:  Option<Entry>,
   command: Option<Command>,
   page:    Option<(Shown, Node)>,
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

fn id_of(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value.as_id().or_else(|| value.as_text()?.parse().ok())
}

fn load() -> Vec<Link> {
   let Some(list) = store::load::<Tree>(KEY) else {
      return Vec::new();
   };
   list
      .items()
      .iter()
      .filter_map(|item| {
         let text = |key: &str| {
            item
               .field(key)
               .and_then(|value| value.as_text())
               .unwrap_or_default()
         };
         Some(Link {
            url:     item.text("url")?,
            title:   text("title"),
            author:  text("author"),
            message: id_of(item.at("message")).unwrap_or(0),
            channel: id_of(item.at("channel")).unwrap_or(0),
            guild:   id_of(item.at("guild")).filter(|guild| *guild != 0),
            added:   id_of(item.at("added")).unwrap_or(0),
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
   match store::write(KEY, &format!("[{}]", items.join(","))) {
      Ok(()) => true,
      Err(err) => {
         app::warn(&format!("{PLUGIN}: saving: {err:?}"));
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
      .list("embeds")
      .iter()
      .find_map(|embed| {
         let url = embed.text("url")?;
         if url != link && !url.starts_with(link) && !link.starts_with(&url) {
            return None;
         }
         embed.text("title").filter(|title| !title.is_empty())
      })
      .unwrap_or_default()
}

fn author_of(message: &Message) -> String {
   message
      .at("author")
      .and_then(|author| {
         ["global_name", "username"]
            .iter()
            .find_map(|key| author.field(key)?.as_text().filter(|name| !name.is_empty()))
      })
      .unwrap_or_else(|| "Someone".to_owned())
}

fn add(message: &Message) {
   let found = links_in(&message.content().unwrap_or_default());
   if found.is_empty() {
      screen::toast("This message has no links");
      return;
   }
   let (Some(id), Some(channel)) = (message.id("id"), message.channel()) else {
      screen::toast("This message can't be saved yet");
      return;
   };
   let author = author_of(message);
   let at = app::clock();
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
      (0, _) => screen::toast("Already on your reading list"),
      (_, false) => screen::toast("Couldn't save your reading list"),
      (1, true) => screen::toast("Added to your reading list"),
      (count, true) => screen::toast(&format!("Added {count} links to your reading list")),
   }
}

fn open() {
   let links = STATE.with_borrow_mut(|state| {
      state.page = None;
      state.links.clone()
   });
   if links.is_empty() {
      screen::toast("Your reading list is empty. Use Read later on a message with a link");
      return;
   }
   let built = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let body = build::scroll()?;
      let column = build::column(0, Gap::Medium)?;
      let actions = build::row(0, Gap::Small)?;
      build::add(
         &actions,
         build::button(COPY_ALL, "Copy all links", ButtonLook::Second),
      );
      column.put(&actions, None);
      let card = build::card(
         Some(&wording::count(
            links.len(),
            "link to read",
            "links to read",
         )),
         None,
      )?;
      for (index, link) in links.iter().enumerate() {
         let offset = u32::try_from(index).ok()?;
         let line = build::row(0, Gap::Small)?;
         let words = build::column(0, Gap::Tiny)?;
         let headline = if link.title.is_empty() {
            wording::clip(&link.url, 100)
         } else {
            wording::clip(&link.title, 100)
         };
         build::add(&words, build::text(&headline, Lettering::Normal));
         build::add(
            &words,
            build::text(
               &format!(
                  "{} · from {} · saved {}",
                  site_of(&link.url),
                  link.author,
                  clock::short(link.added)
               ),
               Lettering::Quiet,
            ),
         );
         line.put(&words, None);
         build::add(
            &line,
            build::button(OPEN_BASE + offset, "Open", ButtonLook::Main),
         );
         build::add(
            &line,
            build::button(DONE_BASE + offset, "Done", ButtonLook::Second),
         );
         if link.channel != 0 {
            build::add(
               &line,
               build::button(JUMP_BASE + offset, "Go to message", ButtonLook::Bare),
            );
         }
         card.put(&line, None);
      }
      column.put(&card, None);
      body.put(&column, None);
      root.put(&body, None);
      Some(root)
   })();
   let Some(root) = built else {
      screen::toast("Your reading list could not be opened");
      return;
   };
   match screen::open_page("Reading list", &root) {
      Ok(mounted) => {
         STATE.with_borrow_mut(|state| {
            state.shown = links.iter().map(|link| link.url.clone()).collect();
            state.page = Some((mounted, root));
         })
      },
      Err(err) => {
         app::warn(&format!("{PLUGIN}: page: {}", err.name()));
         screen::toast("Your reading list could not be opened");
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
         screen::toast("Couldn't save your reading list");
      }
      state.links.len()
   })
}

struct ReadingList;

#[velacord_sdk::plugin(
   web: true,
   warning: "Saves the links you add, with the sender's name and the message and channel IDs, on this PC. Opens a saved link in your browser when you press Open. It contacts no site by itself",
   options: Options,
   description: "Adds Read later to messages with links and keeps them on a reading list you open with /readinglist",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReadingList {
   async fn start() -> Result<(), String> {
      let links = load();
      let action = menus::add(ACTION, Menu::Message, &Row {
         face:       Choice {
            label:  "Read later".to_owned(),
            icon:   Some(Icon::Named("Bookmark".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      let command = commands::add(
         COMMAND,
         "readinglist",
         "Show the links you saved for later",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("{PLUGIN}: no command: {}", err.name())))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.links = links;
         state.action = Some(action);
         state.command = command;
      });
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message
         .content()
         .is_some_and(|text| text.contains("http://") || text.contains("https://"))
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      add(message);
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open();
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if !matches!(event, Touch::Pressed) {
         if tag == PAGE_ROOT && matches!(event, Touch::Closed) {
            STATE.with_borrow_mut(|state| state.page = None);
         }
         return;
      }
      match tag {
         COPY_ALL => {
            let links = STATE.with_borrow(|state| {
               state
                  .links
                  .iter()
                  .map(|link| link.url.clone())
                  .collect::<Vec<_>>()
            });
            screen::copy(&links.join("\n"));
            screen::toast(&format!(
               "Copied {}",
               wording::count(links.len(), "link", "links")
            ));
         },
         tag if tag >= JUMP_BASE => {
            match picked(tag, JUMP_BASE) {
               Some(link) => {
                  if travel::to_message(link.guild, link.channel, link.message).is_err() {
                     screen::toast("Couldn't jump to that message");
                  }
               },
               None => screen::toast("That link is no longer listed"),
            }
         },
         tag if tag >= DONE_BASE => {
            match picked(tag, DONE_BASE) {
               Some(link) => {
                  let left = finish(&link.url);
                  screen::toast("Done");
                  if left == 0 {
                     STATE.with_borrow_mut(|state| state.page = None);
                  } else {
                     open();
                  }
               },
               None => screen::toast("That link is no longer listed"),
            }
         },
         tag if tag >= OPEN_BASE => {
            match picked(tag, OPEN_BASE) {
               Some(link) => {
                  if screen::open_link(&link.url).is_err() {
                     screen::toast("Couldn't open that link");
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
               None => screen::toast("That link is no longer listed"),
            }
         },
         _ => {},
      }
   }
}
