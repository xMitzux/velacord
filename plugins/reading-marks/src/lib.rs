use std::collections::BTreeMap;

use velacord_sdk::{
   FromJson,
   Hold,
   Message,
   Spot,
   ToJson,
   app,
   build,
   clock,
   commands,
   commands::{
      Call,
      Slash,
   },
   marks,
   marks::{
      Drawing,
      Marker,
      Place,
   },
   menus,
   menus::{
      Menu,
      Row,
   },
   names,
   screen,
   screen::Shown,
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

#[derive(Clone, FromJson, ToJson)]
struct Mark {
   message: u64,
   #[json(usual)]
   guild:   Option<u64>,
   #[json(usual)]
   author:  String,
   #[json(usual)]
   excerpt: String,
   #[json(usual)]
   set:     u64,
}

#[derive(Default)]
struct State {
   marks:     BTreeMap<u64, Mark>,
   decorator: Option<Marker>,
   page:      Option<(Shown, Node)>,
   shown:     Vec<u64>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn load() -> BTreeMap<u64, Mark> {
   let mut marks: BTreeMap<u64, Mark> = store::load(KEY).unwrap_or_default();
   for mark in marks.values_mut() {
      mark.guild = mark.guild.filter(|guild| *guild != 0);
   }
   marks
}

fn set_mark(message: &Message) {
   let (Some(id), Some(channel)) = (message.id("id"), message.channel()) else {
      screen::toast("This message can't be marked yet");
      return;
   };
   let mark = Mark {
      message: id,
      guild:   message.guild(),
      author:  names::author(message),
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
      let saved = store::keep(KEY, &state.marks);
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
            names::hashed(*channel)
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
            build::text(
               &format!("set {}", clock::long_recent(mark.set)),
               Lettering::Quiet,
            ),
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
      menus::add(
         ACTION,
         Menu::Message,
         &Row::new("Set reading mark here", "Flag"),
      )
      .hold()?;
      for (tag, name, about) in [
         (RESUME, "resume", "Jump to your reading mark in this chat"),
         (LIST, "readingmarks", "List your reading marks in all chats"),
      ] {
         Slash::new(name, about).offer(tag);
      }
      let decorator = marks::add(HEADER, Place::MessageHeader, 6)
         .inspect_err(|err| app::note(&format!("{PLUGIN}: no header mark: {}", err.name())))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.marks = marks;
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
            .then(|| Drawing::words("your reading mark", VIOLET))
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
         screen::toast("Go to a channel or chat before you do this");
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
                     if !store::keep(KEY, &state.marks) {
                        screen::toast("Your change wasn't saved");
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
