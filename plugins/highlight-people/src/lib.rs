use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Icon,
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
      Place,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   past::{
      self,
      Cell,
   },
   screen,
   store,
};

const PICKED_KEY: &str = "picked";
const AUTHOR_LIMIT: usize = 20_000;
const BATCH: usize = 40;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Body,
   Load,
   Messages,
   Menu,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Shade {
   #[offer(value = "gold", label = "Gold")]
   Gold,
   #[offer(value = "blue", label = "Blue")]
   Blue,
   #[offer(value = "green", label = "Green")]
   Green,
   #[offer(value = "pink", label = "Pink")]
   Pink,
   #[offer(value = "purple", label = "Purple")]
   Purple,
}

impl Shade {
   const fn argb(self) -> u32 {
      match self {
         Self::Gold => 0xFFF0_B232,
         Self::Blue => 0xFF5D_ADEC,
         Self::Green => 0xFF57_F287,
         Self::Pink => 0xFFEB_459E,
         Self::Purple => 0xFFB1_8CFF,
      }
   }
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "people",
      title = "People to highlight",
      about = "Their messages show in your highlight color. You can also right-click someone and pick Highlight messages",
      usual = "",
      ids = "people"
   )]
   people: String,
   #[option(
      key = "shade",
      title = "Highlight color",
      about = "The text color their messages get",
      usual = Shade::Gold
   )]
   shade:  Shade,
}

#[derive(Default)]
struct State {
   listed:    BTreeSet<u64>,
   picked:    BTreeSet<u64>,
   color:     u32,
   authors:   HashMap<u64, u64>,
   asked:     HashSet<u64>,
   waiting:   Vec<u64>,
   decorator: Option<Marker>,
   menu:      Option<Entry>,
   hooks:     Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}

fn load_picked() -> BTreeSet<u64> {
   store::load::<Tree>(PICKED_KEY)
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| item.as_id())
            .collect()
      })
      .unwrap_or_default()
}

fn save_picked(picked: &BTreeSet<u64>) {
   let list = picked
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = store::write(PICKED_KEY, &format!("[{list}]")) {
      app::warn(&format!("highlight-people: saving: {err:?}"));
      screen::toast("Couldn't save who you highlight");
   }
}

fn apply_options(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.listed = ids_in(&options.people);
      state.color = options.shade.argb();
      if let Some(decorator) = &state.decorator {
         decorator.refresh(None);
      }
   });
}

fn highlighted(state: &State, user: u64) -> bool {
   state.listed.contains(&user) || state.picked.contains(&user)
}

fn remember(message: u64, author: u64) {
   STATE.with_borrow_mut(|state| {
      if state.authors.len() >= AUTHOR_LIMIT {
         state.authors.clear();
         state.asked.clear();
      }
      state.authors.insert(message, author);
   });
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
}

async fn look_up(messages: Vec<u64>) {
   for message in messages {
      let rows = past::ask(
         "SELECT CAST(json_extract(CAST(v AS TEXT), '$.author.id') AS TEXT) FROM messages WHERE k LIKE ? LIMIT 1"
            .to_owned(),
         vec![format!("%:{message:020}")],
      )
      .await;
      let author = rows
         .ok()
         .and_then(|rows| cell_text(rows.rows.first()?.first()))
         .and_then(|text| text.parse::<u64>().ok());
      let Some(author) = author else {
         continue;
      };
      remember(message, author);
      STATE.with_borrow(|state| {
         if highlighted(state, author)
            && let Some(decorator) = &state.decorator
         {
            decorator.refresh(Some(message));
         }
      });
   }
}

fn menu_row() -> Row {
   Row {
      face:       Choice {
         label:  "Highlight messages".to_owned(),
         icon:   Some(Icon::Named("Sparkles".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: true,
      children:   vec![Choice {
         label:  "Highlight their messages".to_owned(),
         icon:   None,
         danger: false,
      }],
   }
}

struct HighlightPeople;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Shows messages from people you pick in a color of your choice, so you never miss what they write",
   version: "1.0.1",
   warning: "Saves the IDs of the people you pick on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for HighlightPeople {
   async fn start() -> Result<(), String> {
      let decorator = marks::add(Hook::Body, Place::MessageContent, 0)?;
      let all = Only::ALL;
      let mut hooks = Vec::new();
      match events::listen(Hook::Messages, Event::MessageCreate, all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => app::note(&format!("highlight-people: no new messages: {err:?}")),
      }
      let menu = menus::add(Hook::Menu, On::Person, &menu_row())
         .inspect_err(|err| app::note(&format!("highlight-people: no menu row: {}", err.name())))
         .ok();
      let picked = load_picked();
      STATE.with_borrow_mut(|state| {
         state.decorator = Some(decorator);
         state.menu = menu;
         state.hooks = hooks;
         state.picked = picked;
      });
      apply_options(&Options::load());
      Ok(())
   }

   fn draw(tag: Hook, id: u64) -> Option<Drawing> {
      if tag != Hook::Body {
         return None;
      }
      STATE.with_borrow_mut(|state| {
         if state.listed.is_empty() && state.picked.is_empty() {
            return None;
         }
         match state.authors.get(&id) {
            Some(author) if highlighted(state, *author) => {
               Some(Drawing {
                  pieces: Vec::new(),
                  wash:   Some(state.color),
               })
            },
            Some(_) => None,
            None => {
               if state.asked.insert(id) {
                  state.waiting.push(id);
                  if state.waiting.len() == 1 {
                     app::later(Hook::Load, id);
                  }
               }
               None
            },
         }
      })
   }

   async fn later(tag: Hook, _id: u64) {
      if tag != Hook::Load {
         return;
      }
      loop {
         let batch = STATE.with_borrow_mut(|state| {
            let take = state.waiting.len().min(BATCH);
            state.waiting.drain(..take).collect::<Vec<_>>()
         });
         if batch.is_empty() {
            break;
         }
         look_up(batch).await;
      }
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let json = payload;
      let message = json.id("id");
      let author = json.id("author/id");
      if let (Some(message), Some(author)) = (message, author) {
         remember(message, author);
      }
   }

   fn row_fits(_tag: Hook, _target: On, id: u64) -> bool {
      Some(id) != app::me()
   }

   fn row_children(_tag: Hook, _target: On, id: u64) -> Vec<Choice> {
      let on = STATE.with_borrow(|state| highlighted(state, id));
      vec![Choice {
         label:  if on {
            "Stop highlighting them"
         } else {
            "Highlight their messages"
         }
         .to_owned(),
         icon:   None,
         danger: false,
      }]
   }

   async fn row_chosen(_tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      if STATE.with_borrow(|state| state.listed.contains(&id)) {
         screen::toast(
            "This person is in the plugin settings. Remove them there to stop highlighting",
         );
         return;
      }
      let added = STATE.with_borrow_mut(|state| {
         let added = if state.picked.remove(&id) {
            false
         } else {
            state.picked.insert(id);
            true
         };
         save_picked(&state.picked);
         if let Some(decorator) = &state.decorator {
            decorator.refresh(None);
         }
         added
      });
      screen::toast(if added {
         "Their messages are highlighted now"
      } else {
         "Highlighting is off for them"
      });
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply_options(&options);
   }
}
