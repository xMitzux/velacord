mod clock;
mod names;
use std::{
   cell::RefCell,
   collections::BTreeMap,
};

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
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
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
   action:    Option<Entry>,
   commands:  Vec<Command>,
   decorator: Option<Marker>,
   page:      Option<(Shown, Node)>,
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

fn id_of(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value.as_id().or_else(|| value.as_text()?.parse().ok())
}

fn load() -> BTreeMap<u64, Mark> {
   let Some(saved) = store::load::<Tree>(KEY) else {
      return BTreeMap::new();
   };
   saved
      .entries()
      .into_iter()
      .filter_map(|(channel, mark)| {
         let text = |key: &str| {
            mark
               .field(key)
               .and_then(|value| value.as_text())
               .unwrap_or_default()
         };
         Some((channel.parse().ok()?, Mark {
            message: id_of(mark.at("message"))?,
            guild:   id_of(mark.at("guild")).filter(|guild| *guild != 0),
            author:  text("author"),
            excerpt: text("excerpt"),
            set:     id_of(mark.at("set")).unwrap_or(0),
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
   match store::write(KEY, &format!("{{{body}}}")) {
      Ok(()) => true,
      Err(err) => {
         app::warn(&format!("{PLUGIN}: saving: {err:?}"));
         false
      },
   }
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

fn set_mark(message: &Message) {
   let (Some(id), Some(channel)) = (message.id("id"), message.channel()) else {
      screen::toast("This message can't be marked yet");
      return;
   };
   let mark = Mark {
      message: id,
      guild:   message.guild(),
      author:  author_of(message),
      excerpt: wording::clip(&message.content().unwrap_or_default(), 140),
      set:     app::clock(),
   };
   let outcome = STATE.with_borrow_mut(|state| {
      let replaced = state.marks.insert(channel, mark);
      if state.marks.len() > MOST_MARKS
         && let Some(oldest) = state
            .marks
            .iter()
            .min_by_key(|(_, mark)| mark.set)
            .map(|(channel, _)| *channel)
      {
         state.marks.remove(&oldest);
      }
      let saved = save(&state.marks);
      if let Some(decorator) = &state.decorator {
         if let Some(old) = &replaced {
            decorator.refresh(Some(old.message));
         }
         decorator.refresh(Some(id));
      }
      (saved, replaced.is_some())
   });
   match outcome {
      (false, _) => screen::toast("Couldn't save your reading mark"),
      (true, true) => screen::toast("Reading mark moved here"),
      (true, false) => screen::toast("Reading mark set. Use /resume to come back to it"),
   }
}

fn jump_to(channel: u64, mark: &Mark) {
   if travel::to_message(mark.guild, channel, mark.message).is_err() {
      screen::toast("Couldn't jump to your reading mark");
   }
}

async fn open_list() {
   let marks = STATE.with_borrow_mut(|state| {
      state.page = None;
      state
         .marks
         .iter()
         .map(|(channel, mark)| (*channel, mark.clone()))
         .collect::<Vec<_>>()
   });
   if marks.is_empty() {
      screen::toast("No reading marks yet. Use Set reading mark here on a message");
      return;
   }
   let mut sorted = marks;
   sorted.sort_by(|left, right| right.1.set.cmp(&left.1.set));
   let mut places = Vec::new();
   for (channel, mark) in &sorted {
      places.push(match mark.guild {
         Some(_) => {
            names::channel_name(PLUGIN, *channel)
               .await
               .unwrap_or_else(|| "a channel".to_owned())
         },
         None => "a direct message".to_owned(),
      });
   }
   let built = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let body = build::scroll()?;
      let card = build::card(
         Some(&wording::count(
            sorted.len(),
            "reading mark",
            "reading marks",
         )),
         None,
      )?;
      for (index, (_, mark)) in sorted.iter().enumerate() {
         let offset = u32::try_from(index).ok()?;
         let row = build::row(0, Gap::Small)?;
         let words = build::column(0, Gap::Tiny)?;
         build::add(&words, build::text(&places[index], Lettering::Label));
         let excerpt = if mark.excerpt.is_empty() {
            "(no text)".to_owned()
         } else {
            mark.excerpt.clone()
         };
         build::add(
            &words,
            build::text(&format!("{}: {excerpt}", mark.author), Lettering::Normal),
         );
         build::add(
            &words,
            build::text(&format!("set {}", clock::short(mark.set)), Lettering::Quiet),
         );
         row.put(&words, None);
         build::add(
            &row,
            build::button(JUMP_BASE + offset, "Go to mark", ButtonLook::Main),
         );
         build::add(
            &row,
            build::symbol(REMOVE_BASE + offset, "Remove mark", "Trash"),
         );
         card.put(&row, None);
      }
      body.put(&card, None);
      root.put(&body, None);
      Some(root)
   })();
   let Some(root) = built else {
      screen::toast("Your reading marks could not be opened");
      return;
   };
   match screen::open_page("Reading marks", &root) {
      Ok(mounted) => {
         STATE.with_borrow_mut(|state| {
            state.shown = sorted.iter().map(|(channel, _)| *channel).collect();
            state.page = Some((mounted, root));
         })
      },
      Err(err) => {
         app::warn(&format!("{PLUGIN}: page: {}", err.name()));
         screen::toast("Your reading marks could not be opened");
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
   description: "Lets you set a reading mark in any chat and jump back to it later with /resume, so you can read long chats over several days",
   warning: "Saves up to 300 marks on this PC, each with the sender's name and the first 140 characters of the message",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReadingMarks {
   async fn start() -> Result<(), String> {
      let marks = load();
      let action = menus::add(ACTION, Menu::Message, &Row {
         face:       Choice {
            label:  "Set reading mark here".to_owned(),
            icon:   Some(Icon::Named("Flag".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      let mut commands = Vec::new();
      for (tag, name, about) in [
         (RESUME, "resume", "Jump to your reading mark in this chat"),
         (LIST, "readingmarks", "List your reading marks in all chats"),
      ] {
         match commands::add(tag, name, about, None, &Form::Words) {
            Ok(command) => commands.push(command),
            Err(err) => app::note(&format!("{PLUGIN}: no /{name}: {}", err.name())),
         }
      }
      let decorator = marks::add(HEADER, Place::MessageHeader, 6)
         .inspect_err(|err| app::note(&format!("{PLUGIN}: no header mark: {}", err.name())))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.marks = marks;
         state.action = Some(action);
         state.commands = commands;
         state.decorator = decorator;
      });
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      STATE.with_borrow(|state| {
         state
            .marks
            .values()
            .any(|mark| mark.message == id)
            .then(|| {
               Drawing {
                  pieces: vec![Piece {
                     text:    "your reading mark".to_owned(),
                     color:   Some(VIOLET),
                     symbols: Vec::new(),
                  }],
                  wash:   None,
               }
            })
      })
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      set_mark(message);
   }

   async fn run(tag: u32, Call { spot: place, .. }: Call) -> commands::Answer {
      if tag == LIST {
         open_list().await;
         return commands::Answer::Nothing;
      }
      let Some(channel) = place.channel else {
         screen::toast("Open a channel or chat first");
         return commands::Answer::Nothing;
      };
      match STATE.with_borrow(|state| state.marks.get(&channel).cloned()) {
         Some(mark) => jump_to(channel, &mark),
         None => {
            screen::toast(
               "No reading mark in this chat yet. Use Set reading mark here on a message",
            )
         },
      }
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => STATE.with_borrow_mut(|state| state.page = None),
         (tag, Touch::Pressed) if tag >= REMOVE_BASE => {
            match picked(tag, REMOVE_BASE) {
               Some((channel, mark)) => {
                  let left = STATE.with_borrow_mut(|state| {
                     state.marks.remove(&channel);
                     if !save(&state.marks) {
                        screen::toast("Couldn't save the change");
                     }
                     if let Some(decorator) = &state.decorator {
                        decorator.refresh(Some(mark.message));
                     }
                     state.marks.len()
                  });
                  screen::toast("Reading mark removed");
                  if left == 0 {
                     STATE.with_borrow_mut(|state| state.page = None);
                  } else {
                     open_list().await;
                  }
               },
               None => screen::toast("That mark is no longer listed"),
            }
         },
         (tag, Touch::Pressed) if tag >= JUMP_BASE => {
            match picked(tag, JUMP_BASE) {
               Some((channel, mark)) => jump_to(channel, &mark),
               None => screen::toast("That mark is no longer listed"),
            }
         },
         _ => {},
      }
   }
}
