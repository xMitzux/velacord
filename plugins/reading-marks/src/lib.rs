mod clock;
mod kit;
mod names;

use std::{
   cell::RefCell,
   collections::BTreeMap,
};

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
      Decorator,
      MessageAction,
      Mounted,
      Node,
      Piece,
      Rendered,
      Space,
      TextStyle,
      add_message_action,
      decorate,
      open_page,
      toast,
   },
};
use velacord_sdk::Decoration;

const PLUGIN: &str = "reading-marks";
const KEY: &str = "marks";
const ACTION: u32 = 1;
const RESUME: u32 = 2;
const LIST: u32 = 3;
const HEADER: u32 = 4;
const PAGE_ROOT: u32 = 5;
const JUMP_BASE: u32 = 10_000;
const REMOVE_BASE: u32 = 20_000;
const MOST_MARKS: usize = 300;
const VIOLET: u32 = 0xFFB1_8CFF;

#[derive(Clone)]
struct Mark {
   message: u64,
   guild:   Option<u64>,
   author:  String,
   excerpt: String,
   set:     u64,
}

#[derive(Default)]
struct State {
   marks:     BTreeMap<u64, Mark>,
   action:    Option<Action>,
   commands:  Vec<Command>,
   decorator: Option<Decorator>,
   page:      Option<(Mounted, Node)>,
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

fn load() -> BTreeMap<u64, Mark> {
   let Some(saved) = storage::get(KEY).and_then(|text| Value::parse(&text)) else {
      return BTreeMap::new();
   };
   saved
      .entries()
      .into_iter()
      .filter_map(|(channel, mark)| {
         let text = |key: &str| mark.get(key).and_then(|value| value.text()).unwrap_or_default();
         Some((channel.parse().ok()?, Mark {
            message: id_of(mark.get("message"))?,
            guild:   id_of(mark.get("guild")).filter(|guild| *guild != 0),
            author:  text("author"),
            excerpt: text("excerpt"),
            set:     id_of(mark.get("set")).unwrap_or(0),
         }))
      })
      .collect()
}

fn save(marks: &BTreeMap<u64, Mark>) -> bool {
   let body = marks
      .iter()
      .map(|(channel, mark)| {
         format!(
            "\"{channel}\":{{\"message\":\"{}\",\"guild\":\"{}\",\"author\":{},\"excerpt\":{},\"set\":{}}}",
            mark.message,
            mark.guild.unwrap_or(0),
            quoted(&mark.author),
            quoted(&mark.excerpt),
            mark.set
         )
      })
      .collect::<Vec<_>>()
      .join(",");
   match storage::set(KEY, &format!("{{{body}}}")) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: saving: {err:?}"));
         false
      },
   }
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

fn set_mark(message: &Message) {
   let (Some(id), Some(channel)) = (message.id(), message.channel()) else {
      toast("This message can't be marked yet");
      return;
   };
   let mark = Mark {
      message: id,
      guild:   message.guild(),
      author:  author_of(message),
      excerpt: kit::clip(&message.content().unwrap_or_default(), 140),
      set:     now(),
   };
   let outcome = STATE.with_borrow_mut(|state| {
      let replaced = state.marks.insert(channel, mark);
      if state.marks.len() > MOST_MARKS
         && let Some(oldest) = state.marks.iter().min_by_key(|(_, mark)| mark.set).map(|(channel, _)| *channel)
      {
         state.marks.remove(&oldest);
      }
      let saved = save(&state.marks);
      if let Some(decorator) = &state.decorator {
         if let Some(old) = &replaced {
            decorator.invalidate(Some(old.message));
         }
         decorator.invalidate(Some(id));
      }
      (saved, replaced.is_some())
   });
   match outcome {
      (false, _) => toast("Couldn't save your reading mark"),
      (true, true) => toast("Reading mark moved here"),
      (true, false) => toast("Reading mark set. Use /resume to come back to it"),
   }
}

fn jump_to(channel: u64, mark: &Mark) {
   if open_message(mark.guild, channel, mark.message).is_err() {
      toast("Couldn't jump to your reading mark");
   }
}

async fn open_list() {
   let marks = STATE.with_borrow_mut(|state| {
      state.page = None;
      state.marks.iter().map(|(channel, mark)| (*channel, mark.clone())).collect::<Vec<_>>()
   });
   if marks.is_empty() {
      toast("No reading marks yet. Use Set reading mark here on a message");
      return;
   }
   let mut sorted = marks;
   sorted.sort_by(|left, right| right.1.set.cmp(&left.1.set));
   let mut places = Vec::new();
   for (channel, mark) in &sorted {
      places.push(match mark.guild {
         Some(_) => names::channel_name(PLUGIN, *channel).await.unwrap_or_else(|| "a channel".to_owned()),
         None => "a direct message".to_owned(),
      });
   }
   let built = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let body = kit::scroll()?;
      let card = kit::card(Some(&kit::count(sorted.len(), "reading mark", "reading marks")), None)?;
      for (index, (_, mark)) in sorted.iter().enumerate() {
         let offset = u32::try_from(index).ok()?;
         let row = kit::row(0, Space::Sm)?;
         let words = kit::column(0, Space::Xs)?;
         kit::add(&words, kit::text(&places[index], TextStyle::Label));
         let excerpt = if mark.excerpt.is_empty() { "(no text)".to_owned() } else { mark.excerpt.clone() };
         kit::add(&words, kit::text(&format!("{}: {excerpt}", mark.author), TextStyle::Body));
         kit::add(&words, kit::text(&format!("set {}", clock::short(mark.set)), TextStyle::Muted));
         row.insert(&words, None);
         kit::add(&row, kit::button(JUMP_BASE + offset, "Go to mark", ButtonStyle::Primary));
         kit::add(&row, kit::icon_button(REMOVE_BASE + offset, "Remove mark", "Trash"));
         card.insert(&row, None);
      }
      body.insert(&card, None);
      root.insert(&body, None);
      Some(root)
   })();
   let Some(root) = built else {
      toast("Your reading marks could not be opened");
      return;
   };
   match open_page("Reading marks", &root) {
      Ok(mounted) => STATE.with_borrow_mut(|state| {
         state.shown = sorted.iter().map(|(channel, _)| *channel).collect();
         state.page = Some((mounted, root));
      }),
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: page: {}", err.name()));
         toast("Your reading marks could not be opened");
      },
   }
}

fn picked(tag: u32, base: u32) -> Option<(u64, Mark)> {
   STATE.with_borrow(|state| {
      let channel = *state.shown.get(usize::try_from(tag - base).ok()?)?;
      Some((channel, state.marks.get(&channel)?.clone()))
   })
}

struct ReadingMarks;

#[velacord_sdk::plugin(
   grants: [gateway, navigation],
   description: "Lets you set a reading mark in any chat and jump back to it later with /resume, so you can read long chats over several days",
   warning: "Saves up to 300 marks on this PC, each with the sender's name and the first 140 characters of the message",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReadingMarks {
   async fn init() -> Result<(), String> {
      let marks = load();
      let action = add_message_action(ACTION, &MessageAction {
         row:         Choice {
            label:  "Set reading mark here".to_owned(),
            icon:   Some(Icon::Mana("Flag".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      let mut commands = Vec::new();
      for (tag, name, about) in [
         (RESUME, "resume", "Jump to your reading mark in this chat"),
         (LIST, "readingmarks", "List your reading marks in all chats"),
      ] {
         match register(tag, name, about, None) {
            Ok(command) => commands.push(command),
            Err(err) => write(Level::Info, &format!("{PLUGIN}: no /{name}: {}", err.name())),
         }
      }
      let decorator = decorate(HEADER, Decoration::MessageHeader.name(), 6)
         .inspect_err(|err| write(Level::Info, &format!("{PLUGIN}: no header mark: {}", err.name())))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.marks = marks;
         state.action = Some(action);
         state.commands = commands;
         state.decorator = decorator;
      });
      Ok(())
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      STATE.with_borrow(|state| {
         state.marks.values().any(|mark| mark.message == id).then(|| Rendered {
            pieces: vec![Piece {
               text:  "your reading mark".to_owned(),
               color: Some(VIOLET),
               icons: Vec::new(),
            }],
            tint:   None,
         })
      })
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      set_mark(message);
   }

   async fn command(tag: u32, _args: String, place: Place) -> Outcome {
      if tag == LIST {
         open_list().await;
         return Outcome::None;
      }
      let Some(channel) = place.channel else {
         toast("Open a channel or chat first");
         return Outcome::None;
      };
      match STATE.with_borrow(|state| state.marks.get(&channel).cloned()) {
         Some(mark) => jump_to(channel, &mark),
         None => toast("No reading mark in this chat yet. Use Set reading mark here on a message"),
      }
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => STATE.with_borrow_mut(|state| state.page = None),
         (tag, Event::Press) if tag >= REMOVE_BASE => match picked(tag, REMOVE_BASE) {
            Some((channel, mark)) => {
               let left = STATE.with_borrow_mut(|state| {
                  state.marks.remove(&channel);
                  if !save(&state.marks) {
                     toast("Couldn't save the change");
                  }
                  if let Some(decorator) = &state.decorator {
                     decorator.invalidate(Some(mark.message));
                  }
                  state.marks.len()
               });
               toast("Reading mark removed");
               if left == 0 {
                  STATE.with_borrow_mut(|state| state.page = None);
               } else {
                  open_list().await;
               }
            },
            None => toast("That mark is no longer listed"),
         },
         (tag, Event::Press) if tag >= JUMP_BASE => match picked(tag, JUMP_BASE) {
            Some((channel, mark)) => jump_to(channel, &mark),
            None => toast("That mark is no longer listed"),
         },
         _ => {},
      }
   }
}
