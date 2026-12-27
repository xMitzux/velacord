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
      toast,
   },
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "collections",
      title = "Your collections",
      description = "One name per line. They show when you pick Save to collection on a message",
      default = "Favorites\nTo answer\nFunny\nUseful",
      multiline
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
   saved:     Vec<Saved>,
   names:     Vec<String>,
   action:    Option<Action>,
   command:   Option<Command>,
   page:      Option<(Mounted, Node, Node)>,
   filter:    String,
   shown:     Vec<u64>,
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
   let Some(list) = storage::get(KEY).and_then(|text| Value::parse(&text)) else {
      return Vec::new();
   };
   list
      .items()
      .iter()
      .filter_map(|item| {
         let id = |key: &str| {
            item.get(key).and_then(|value| value.unsigned().or_else(|| value.text()?.parse().ok()))
         };
         Some(Saved {
            id:         id("id")?,
            channel:    id("channel")?,
            guild:      id("guild").filter(|guild| *guild != 0),
            author:     item.get("author").and_then(|value| value.text()).unwrap_or_default(),
            text:       item.get("text").and_then(|value| value.text()).unwrap_or_default(),
            at:         id("at").unwrap_or(0),
            collection: item.get("collection").and_then(|value| value.text())?,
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
   match storage::set(KEY, &format!("[{}]", items.join(","))) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: saving: {err:?}"));
         false
      },
   }
}

fn register_action(names: &[String]) {
   let children = names
      .iter()
      .map(|name| Choice {
         label:  name.clone(),
         icon:   None,
         danger: false,
      })
      .collect();
   let old = STATE.with_borrow_mut(|state| state.action.take());
   drop(old);
   let action = add_message_action(ACTION, &MessageAction {
      row: Choice {
         label:  "Save to collection".to_owned(),
         icon:   Some(Icon::Mana("Collection".to_owned())),
         danger: false,
      },
      priority: 0,
      conditional: false,
      children,
   })
   .inspect_err(|err| write(Level::Warn, &format!("{PLUGIN}: no message action: {}", err.name())))
   .ok();
   STATE.with_borrow_mut(|state| {
      state.action = action;
      state.names = names.to_vec();
   });
}

fn summary(message: &Message) -> String {
   let mut text = message.content().unwrap_or_default();
   let files = message
      .attachments()
      .iter()
      .filter_map(|attachment| attachment.filename())
      .collect::<Vec<_>>();
   if !files.is_empty() {
      let joined = files.join(", ");
      text = if text.is_empty() { format!("[{joined}]") } else { format!("{text} [{joined}]") };
   }
   if text.is_empty() && !message.embeds().is_empty() {
      text = "[embed]".to_owned();
   }
   text.chars().take(LONGEST_TEXT).collect()
}

fn author_of(message: &Message) -> String {
   let json = message.json();
   json
      .get("author")
      .and_then(|author| {
         author
            .get("global_name")
            .and_then(|name| name.text())
            .filter(|name| !name.is_empty())
            .or_else(|| author.get("username").and_then(|name| name.text()))
      })
      .or_else(|| message.author().and_then(|author| author.username()))
      .unwrap_or_else(|| "Someone".to_owned())
}

fn add(message: &Message, collection: String) {
   let (Some(id), Some(channel)) = (message.id(), message.channel()) else {
      toast("This message can't be saved yet");
      return;
   };
   let entry = Saved {
      id,
      channel,
      guild: message.guild(),
      author: author_of(message),
      text: summary(message),
      at: now(),
      collection: collection.clone(),
   };
   let outcome = STATE.with_borrow_mut(|state| {
      if state.saved.iter().any(|known| known.id == id && known.collection == collection) {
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
   toast(&outcome.unwrap_or_else(|| format!("Saved to {collection}")));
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
   let column = kit::column(0, Space::Md)?;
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
      let card = kit::card(Some(&format!("{name} · {}", inside.len())), None)?;
      for entry in inside {
         if shown.len() >= MOST_SHOWN {
            break;
         }
         let offset = u32::try_from(shown.len()).ok()?;
         shown.push(entry.id);
         let line = kit::row(0, Space::Sm)?;
         let words = kit::column(0, Space::Xs)?;
         kit::add(&words, kit::text(&kit::clip(&entry.text, 220), TextStyle::Body));
         kit::add(
            &words,
            kit::text(
               &format!("{} · written {}", entry.author, clock::short(clock::snowflake_ms(entry.id))),
               TextStyle::Muted,
            ),
         );
         line.insert(&words, None);
         kit::add(&line, kit::button(JUMP_BASE + offset, "Go to message", ButtonStyle::Ghost));
         kit::add(&line, kit::icon_button(COPY_BASE + offset, "Copy text", "Copy"));
         kit::add(&line, kit::icon_button(REMOVE_BASE + offset, "Remove from collection", "Trash"));
         card.insert(&line, None);
      }
      column.insert(&card, None);
   }
   if shown.is_empty() {
      kit::add(&column, kit::text("Nothing matches your search", TextStyle::Muted));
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
      toast("Nothing saved yet. Use Save to collection on a message");
      return;
   }
   let built = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      kit::add(&root, kit::search(SEARCH, "", "Search saved messages"));
      let body = kit::scroll()?;
      let (list, shown) = listing(&saved, &names, "")?;
      body.insert(&list, None);
      root.insert(&body, None);
      Some((root, body, list, shown))
   })();
   let Some((root, body, list, shown)) = built else {
      toast("Your collections could not be opened");
      return;
   };
   match open_page("Saved messages", &root) {
      Ok(mounted) => STATE.with_borrow_mut(|state| {
         state.shown = shown;
         state.page = Some((mounted, body, list));
         drop(root);
      }),
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: page: {}", err.name()));
         toast("Your collections could not be opened");
      },
   }
}

fn redraw() {
   let (saved, names, filter) =
      STATE.with_borrow(|state| (state.saved.clone(), state.names.clone(), state.filter.clone()));
   let Some((list, shown)) = listing(&saved, &names, &filter) else {
      return;
   };
   STATE.with_borrow_mut(|state| {
      let Some((_, body, old)) = state.page.as_mut() else {
         return;
      };
      body.remove(old);
      body.insert(&list, None);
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
   grants: [navigation],
   settings: Options,
   description: "Saves messages into your own named collections on this device and lists them with /collections",
   version: "1.0.3",
   warning: "Saves the text, author name and place of each message you save on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MessageCollections {
   async fn init() -> Result<(), String> {
      let saved = load();
      STATE.with_borrow_mut(|state| state.saved = saved);
      register_action(&collection_names(&Options::load().collections));
      let command = register(COMMAND, "collections", "Show your saved messages", None)
         .inspect_err(|err| write(Level::Info, &format!("{PLUGIN}: no command: {}", err.name())))
         .ok();
      STATE.with_borrow_mut(|state| state.command = command);
      Ok(())
   }

   async fn message_action(_tag: u32, child: Option<u32>, message: &Message) {
      let names = STATE.with_borrow(|state| state.names.clone());
      let index = child.and_then(|child| usize::try_from(child).ok()).unwrap_or(0);
      match names.get(index) {
         Some(name) => add(message, name.clone()),
         None => toast("Pick a collection from the list"),
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open();
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => STATE.with_borrow_mut(|state| state.page = None),
         (SEARCH, Event::Input(text) | Event::Submit(text)) => {
            STATE.with_borrow_mut(|state| state.filter = text.trim().to_owned());
            redraw();
         },
         (tag, Event::Press) if tag >= REMOVE_BASE => {
            let Some(entry) = picked(tag, REMOVE_BASE) else {
               toast("That message is no longer listed");
               return;
            };
            let saved = STATE.with_borrow_mut(|state| {
               state.saved.retain(|known| !(known.id == entry.id && known.collection == entry.collection));
               save(&state.saved)
            });
            toast(if saved { "Removed" } else { "Couldn't save the change" });
            redraw();
         },
         (tag, Event::Press) if tag >= COPY_BASE => match picked(tag, COPY_BASE) {
            Some(entry) => {
               copy(&entry.text);
               toast("Copied");
            },
            None => toast("That message is no longer listed"),
         },
         (tag, Event::Press) if tag >= JUMP_BASE => match picked(tag, JUMP_BASE) {
            Some(entry) => {
               if open_message(entry.guild, entry.channel, entry.id).is_err() {
                  toast("Couldn't jump to that message");
               }
            },
            None => toast("That message is no longer listed"),
         },
         _ => {},
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      register_action(&collection_names(&options.collections));
   }
}
