use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   Tree,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   past,
};

const PLUGIN: &str = "reply-marks";
const HEADER: u32 = 1;
const BODY: u32 = 2;
const CREATED: u32 = 3;
const LOOKUP: u32 = 4;
const KEPT: usize = 8192;
const AUTHORS_KEPT: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Shade {
   #[offer(value = "blue", label = "Blue")]
   Blue,
   #[offer(value = "green", label = "Green")]
   Green,
   #[offer(value = "pink", label = "Pink")]
   Pink,
   #[offer(value = "gold", label = "Gold")]
   Gold,
   #[offer(value = "purple", label = "Purple")]
   Purple,
}

impl Shade {
   const fn rgb(self) -> u32 {
      match self {
         Self::Blue => 0x5DADEC,
         Self::Green => 0x57F287,
         Self::Pink => 0xEB459E,
         Self::Gold => 0xF0B232,
         Self::Purple => 0xB18CFF,
      }
   }
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "shade",
      title = "Color",
      about = "The color of the mark",
      usual = Shade::Blue
   )]
   shade:  Shade,
   #[option(
      key = "tint",
      title = "Color the message text too",
      about = "Gives the text of replies to you a light shade of the same color",
      usual = false
   )]
   tint:   bool,
   #[option(
      key = "pinged",
      title = "Also mark replies that pinged you",
      about = "Discord already highlights those, so they are left alone unless you turn this on",
      usual = false
   )]
   pinged: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
   Plain,
   ToMe { pinged: bool },
}

#[derive(Default)]
struct State {
   verdicts: HashMap<u64, Verdict>,
   order:    VecDeque<u64>,
   pending:  HashSet<u64>,
   authors:  HashMap<u64, u64>,
   color:    u32,
   tint:     bool,
   pinged:   bool,
   header:   Option<Marker>,
   body:     Option<Marker>,
   hooks:    Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn invalidate(state: &State, id: Option<u64>) {
   for decorator in [&state.header, &state.body].into_iter().flatten() {
      decorator.refresh(id);
   }
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.color = options.shade.rgb();
      state.tint = options.tint;
      state.pinged = options.pinged;
      invalidate(state, None);
   });
}

fn id_of(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value.as_id().or_else(|| value.as_text()?.parse().ok())
}

fn learn_author(id: u64, author: u64) {
   STATE.with_borrow_mut(|state| {
      if state.authors.len() >= AUTHORS_KEPT {
         state.authors.clear();
      }
      state.authors.insert(id, author);
   });
}

fn remember(id: u64, verdict: Verdict) {
   STATE.with_borrow_mut(|state| {
      state.pending.remove(&id);
      let before = state.verdicts.insert(id, verdict);
      if before.is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.verdicts.remove(&old);
         }
      }
      if before != Some(verdict) {
         invalidate(state, Some(id));
      }
   });
}

fn pinged(message: &Tree, me: u64) -> bool {
   message
      .list("mentions")
      .iter()
      .any(|user| id_of(user.at("id")) == Some(me))
}

async fn judge(message: &Tree) -> Verdict {
   let Some(me) = app::me() else {
      return Verdict::Plain;
   };
   let author = message
      .at("author")
      .and_then(|author| id_of(author.at("id")));
   if author == Some(me) {
      return Verdict::Plain;
   }
   let Some(target) = id_of(
      message
         .at("message_reference")
         .and_then(|reference| reference.at("message_id")),
   ) else {
      return Verdict::Plain;
   };
   let kind = message.id("type").unwrap_or(0);
   if kind != 19 {
      return Verdict::Plain;
   }
   let mut replied_to = message
      .at("referenced_message")
      .and_then(|reference| reference.at("author"))
      .and_then(|author| id_of(author.at("id")));
   if replied_to.is_none() {
      replied_to = STATE.with_borrow(|state| state.authors.get(&target).copied());
   }
   if replied_to.is_none() {
      replied_to = past::message(target)
         .await
         .and_then(|original| original.at("author"))
         .and_then(|author| id_of(author.at("id")));
   }
   if replied_to == Some(me) {
      Verdict::ToMe {
         pinged: pinged(message, me),
      }
   } else {
      Verdict::Plain
   }
}

struct ReplyMarks;

#[velacord_sdk::plugin(
   options: Options,
   description: "Marks replies to your messages in a color of your choice, also the ones that didn't ping you",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReplyMarks {
   async fn start() -> Result<(), String> {
      let header =
         marks::add(HEADER, Place::MessageHeader, 4).map_err(|err| err.name().to_owned())?;
      let body = marks::add(BODY, Place::MessageText, 0)
         .inspect_err(|err| app::note(&format!("{PLUGIN}: no text color: {}", err.name())))
         .ok();
      let all = Only::ALL;
      let hooks = match events::listen(CREATED, Event::MessageCreate, all) {
         Ok(hook) => vec![hook],
         Err(err) => {
            app::note(&format!("{PLUGIN}: no new messages: {err:?}"));
            Vec::new()
         },
      };
      STATE.with_borrow_mut(|state| {
         state.header = Some(header);
         state.body = body;
         state.hooks = hooks;
      });
      apply(&Options::load());
      Ok(())
   }

   fn draw(tag: u32, id: u64) -> Option<Drawing> {
      STATE.with_borrow_mut(|state| {
         let Some(verdict) = state.verdicts.get(&id).copied() else {
            if state.pending.insert(id) {
               app::later(LOOKUP, id);
            }
            return None;
         };
         let Verdict::ToMe { pinged } = verdict else {
            return None;
         };
         if pinged && !state.pinged {
            return None;
         }
         if tag == BODY {
            return state.tint.then(|| {
               Drawing {
                  pieces: Vec::new(),
                  wash:   Some(0x6600_0000 | state.color),
               }
            });
         }
         Some(Drawing {
            pieces: vec![Piece {
               text:    "replied to you".to_owned(),
               color:   Some(0xFF00_0000 | state.color),
               symbols: Vec::new(),
            }],
            wash:   None,
         })
      })
   }

   async fn later(_tag: u32, id: u64) {
      let Some(message) = past::message(id).await else {
         remember(id, Verdict::Plain);
         return;
      };
      let json = message;
      let verdict = judge(&json).await;
      remember(id, verdict);
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let json = payload;
      let Some(id) = id_of(json.at("id")) else {
         return;
      };
      if let Some(author) = json.at("author").and_then(|author| id_of(author.at("id"))) {
         learn_author(id, author);
      }
      let verdict = judge(&json).await;
      remember(id, verdict);
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
