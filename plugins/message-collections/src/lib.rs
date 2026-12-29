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

const PLUGIN: &str = "message-collections";
const KEY: &str = "saved";
const ACTION: u32 = 1;
const COMMAND: u32 = 2;
const PAGE_ROOT: u32 = 3;
const SEARCH: u32 = 4;
const JUMP_BASE: u32 = 10_000;
const COPY_BASE: u32 = 20_000;
const REMOVE_BASE: u32 = 30_000;
const MOST_SAVED: usize = 1000;
const LONGEST_TEXT: usize = 600;
const MOST_COLLECTIONS: usize = 12;
const MOST_SHOWN: usize = 300;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "collections",
      title = "Your collections",
      about = "One name per line. They show when you pick Save to collection on a message",
      usual = "Favorites\nTo answer\nFunny\nUseful",
      lines
   )]
   collections: String,
}

#[derive(Clone)]
struct Saved {
   id:         u64,
   channel:    u64,
   guild:      Option<u64>,
   author:     String,
   text:       String,
   at:         u64,
   collection: String,
}

#[derive(Default)]
struct State {
   saved:   Vec<Saved>,
   names:   Vec<String>,
   action:  Option<Entry>,
   command: Option<Command>,
   page:    Option<(Shown, Node, Node)>,
   filter:  String,
   shown:   Vec<u64>,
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
         b'\n' => "\\n".to_owned(),
         b'\t' => "\\t".to_owned(),
         b'\r' => String::new(),
         _ => " ".to_owned(),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn collection_names(text: &str) -> Vec<String> {
   let mut names: Vec<String> = Vec::new();
   for line in text.lines() {
      let name = line.trim().chars().take(40).collect::<String>();
      if !name.is_empty() && !names.iter().any(|known| known.eq_ignore_ascii_case(&name)) {
         names.push(name);
      }
      if names.len() >= MOST_COLLECTIONS {
         break;
      }
   }
   if names.is_empty() {
      names.push("Favorites".to_owned());
   }
   names
}

fn load() -> Vec<Saved> {
   let Some(list) = store::load::<Tree>(KEY) else {
      return Vec::new();
   };
   list
      .items()
      .iter()
      .filter_map(|item| {
         let id = |key: &str| {
            item
               .field(key)
               .and_then(|value| value.as_id().or_else(|| value.as_text()?.parse().ok()))
         };
         Some(Saved {
            id:         id("id")?,
            channel:    id("channel")?,
            guild:      id("guild").filter(|guild| *guild != 0),
            author:     item.text("author").unwrap_or_default(),
            text:       item.text("text").unwrap_or_default(),
            at:         id("at").unwrap_or(0),
            collection: item.text("collection")?,
         })
      })
      .collect()
}

fn save(saved: &[Saved]) -> bool {
   let items = saved
      .iter()
      .map(|entry| {
         format!(
            "{{\"id\":\"{}\",\"channel\":\"{}\",\"guild\":\"{}\",\"author\":{},\"text\":{},\"at\":{},\"collection\":{}}}",
            entry.id,
            entry.channel,
            entry.guild.unwrap_or(0),
            quoted(&entry.author),
            quoted(&entry.text),
            entry.at,
            quoted(&entry.collection)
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

fn register_action(names: &[String]) {
   let children = names
      .iter()
      .map(|name| {
         Choice {
            label:  name.clone(),
            icon:   None,
            danger: false,
         }
      })
      .collect();
   let old = STATE.with_borrow_mut(|state| state.action.take());
   drop(old);
   let action = menus::add(ACTION, Menu::Message, &Row {
      face: Choice {
         label:  "Save to collection".to_owned(),
         icon:   Some(Icon::Named("Collection".to_owned())),
         danger: false,
      },
      order: 0,
      asks_first: false,
      children,
   })
   .inspect_err(|err| app::warn(&format!("{PLUGIN}: no message action: {}", err.name())))
   .ok();
   STATE.with_borrow_mut(|state| {
      state.action = action;
      state.names = names.to_vec();
   });
}

fn summary(message: &Message) -> String {
   let mut text = message.content().unwrap_or_default();
   let files = message
      .list("attachments")
      .iter()
      .filter_map(|attachment| attachment.text("filename"))
      .collect::<Vec<_>>();
   if !files.is_empty() {
      let joined = files.join(", ");
      text = if text.is_empty() {
         format!("[{joined}]")
      } else {
         format!("{text} [{joined}]")
      };
   }
   if text.is_empty() && !message.list("embeds").is_empty() {
      text = "[embed]".to_owned();
   }
   text.chars().take(LONGEST_TEXT).collect()
}

fn author_of(message: &Message) -> String {
   let json = message;
   json
      .at("author")
      .and_then(|author| {
         author
            .text("global_name")
            .filter(|name| !name.is_empty())
            .or_else(|| author.text("username"))
      })
      .or_else(|| message.text("author/username"))
      .unwrap_or_else(|| "Someone".to_owned())
}

fn add(message: &Message, collection: String) {
   let (Some(id), Some(channel)) = (message.id("id"), message.channel()) else {
      screen::toast("This message can't be saved yet");
      return;
   };
   let entry = Saved {
      id,
      channel,
      guild: message.guild(),
      author: author_of(message),
      text: summary(message),
      at: app::clock(),
      collection: collection.clone(),
   };
   let outcome = STATE.with_borrow_mut(|state| {
      if state
         .saved
         .iter()
         .any(|known| known.id == id && known.collection == collection)
      {
         return Some(format!("Already in {collection}"));
      }
      if state.saved.len() >= MOST_SAVED {
         return Some("Your collections are full. Remove a few saved messages first".to_owned());
      }
      state.saved.insert(0, entry);
      if save(&state.saved) {
         None
      } else {
         state.saved.remove(0);
         Some("Couldn't save the message".to_owned())
      }
   });
   screen::toast(&outcome.unwrap_or_else(|| format!("Saved to {collection}")));
}

fn matches(entry: &Saved, filter: &str) -> bool {
   if filter.is_empty() {
      return true;
   }
   let filter = filter.to_lowercase();
   entry.text.to_lowercase().contains(&filter)
      || entry.author.to_lowercase().contains(&filter)
      || entry.collection.to_lowercase().contains(&filter)
}

fn listing(saved: &[Saved], names: &[String], filter: &str) -> Option<(Node, Vec<u64>)> {
   let column = build::column(0, Gap::Medium)?;
   let mut shown = Vec::new();
   let mut groups = names.to_vec();
   for entry in saved {
      if !groups.iter().any(|name| *name == entry.collection) {
         groups.push(entry.collection.clone());
      }
   }
   for name in groups {
      let inside = saved
         .iter()
         .filter(|entry| entry.collection == name && matches(entry, filter))
         .collect::<Vec<_>>();
      if inside.is_empty() {
         continue;
      }
      let card = build::card(Some(&format!("{name} · {}", inside.len())), None)?;
      for entry in inside {
         if shown.len() >= MOST_SHOWN {
            break;
         }
         let offset = u32::try_from(shown.len()).ok()?;
         shown.push(entry.id);
         let line = build::row(0, Gap::Small)?;
         let words = build::column(0, Gap::Tiny)?;
         build::add(
            &words,
            build::text(&wording::clip(&entry.text, 220), Lettering::Normal),
         );
         build::add(
            &words,
            build::text(
               &format!(
                  "{} · written {}",
                  entry.author,
                  clock::short(clock::snowflake_ms(entry.id))
               ),
               Lettering::Quiet,
            ),
         );
         line.put(&words, None);
         build::add(
            &line,
            build::button(JUMP_BASE + offset, "Go to message", ButtonLook::Bare),
         );
         build::add(
            &line,
            build::symbol(COPY_BASE + offset, "Copy text", "Copy"),
         );
         build::add(
            &line,
            build::symbol(REMOVE_BASE + offset, "Remove from collection", "Trash"),
         );
         card.put(&line, None);
      }
      column.put(&card, None);
   }
   if shown.is_empty() {
      build::add(
         &column,
         build::text("Nothing matches your search", Lettering::Quiet),
      );
   }
   Some((column, shown))
}

fn open() {
   let (saved, names) = STATE.with_borrow_mut(|state| {
      state.page = None;
      state.filter.clear();
      (state.saved.clone(), state.names.clone())
   });
   if saved.is_empty() {
      screen::toast("Nothing saved yet. Use Save to collection on a message");
      return;
   }
   let built = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      build::add(&root, build::search(SEARCH, "", "Search saved messages"));
      let body = build::scroll()?;
      let (list, shown) = listing(&saved, &names, "")?;
      body.put(&list, None);
      root.put(&body, None);
      Some((root, body, list, shown))
   })();
   let Some((root, body, list, shown)) = built else {
      screen::toast("Your collections could not be opened");
      return;
   };
   match screen::open_page("Saved messages", &root) {
      Ok(mounted) => {
         STATE.with_borrow_mut(|state| {
            state.shown = shown;
            state.page = Some((mounted, body, list));
            drop(root);
         })
      },
      Err(err) => {
         app::warn(&format!("{PLUGIN}: page: {}", err.name()));
         screen::toast("Your collections could not be opened");
      },
   }
}

fn redraw() {
   let (saved, names, filter) = STATE.with_borrow(|state| {
      (
         state.saved.clone(),
         state.names.clone(),
         state.filter.clone(),
      )
   });
   let Some((list, shown)) = listing(&saved, &names, &filter) else {
      return;
   };
   STATE.with_borrow_mut(|state| {
      let Some((_, body, old)) = state.page.as_mut() else {
         return;
      };
      body.take(old);
      body.put(&list, None);
      *old = list;
      state.shown = shown;
   });
}

fn picked(tag: u32, base: u32) -> Option<Saved> {
   STATE.with_borrow(|state| {
      let id = *state.shown.get(usize::try_from(tag - base).ok()?)?;
      state.saved.iter().find(|entry| entry.id == id).cloned()
   })
}

struct MessageCollections;

#[velacord_sdk::plugin(
   options: Options,
   description: "Saves messages into your own named collections on this device and lists them with /collections",
   version: "1.0.3",
   warning: "Saves the text, author name and place of each message you save on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MessageCollections {
   async fn start() -> Result<(), String> {
      let saved = load();
      STATE.with_borrow_mut(|state| state.saved = saved);
      register_action(&collection_names(&Options::load().collections));
      let command = commands::add(
         COMMAND,
         "collections",
         "Show your saved messages",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("{PLUGIN}: no command: {}", err.name())))
      .ok();
      STATE.with_borrow_mut(|state| state.command = command);
      Ok(())
   }

   async fn message_chosen(_tag: u32, child: Option<u32>, message: &Message) {
      let names = STATE.with_borrow(|state| state.names.clone());
      let index = child
         .and_then(|child| usize::try_from(child).ok())
         .unwrap_or(0);
      match names.get(index) {
         Some(name) => add(message, name.clone()),
         None => screen::toast("Pick a collection from the list"),
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open();
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => STATE.with_borrow_mut(|state| state.page = None),
         (SEARCH, Touch::Typed(text) | Touch::Entered(text)) => {
            STATE.with_borrow_mut(|state| state.filter = text.trim().to_owned());
            redraw();
         },
         (tag, Touch::Pressed) if tag >= REMOVE_BASE => {
            let Some(entry) = picked(tag, REMOVE_BASE) else {
               screen::toast("That message is no longer listed");
               return;
            };
            let saved = STATE.with_borrow_mut(|state| {
               state
                  .saved
                  .retain(|known| !(known.id == entry.id && known.collection == entry.collection));
               save(&state.saved)
            });
            screen::toast(if saved {
               "Removed"
            } else {
               "Couldn't save the change"
            });
            redraw();
         },
         (tag, Touch::Pressed) if tag >= COPY_BASE => {
            match picked(tag, COPY_BASE) {
               Some(entry) => {
                  screen::copy(&entry.text);
                  screen::toast("Copied");
               },
               None => screen::toast("That message is no longer listed"),
            }
         },
         (tag, Touch::Pressed) if tag >= JUMP_BASE => {
            match picked(tag, JUMP_BASE) {
               Some(entry) => {
                  if travel::to_message(entry.guild, entry.channel, entry.id).is_err() {
                     screen::toast("Couldn't jump to that message");
                  }
               },
               None => screen::toast("That message is no longer listed"),
            }
         },
         _ => {},
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      register_action(&collection_names(&options.collections));
   }
}
