use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
      HashSet,
   },
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      Decorator,
      MenuAction,
      MenuTarget,
      Rendered,
      add_menu_action,
      decorate,
      toast,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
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

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Shade {
   #[choice(value = "gold", label = "Gold")]
   Gold,
   #[choice(value = "blue", label = "Blue")]
   Blue,
   #[choice(value = "green", label = "Green")]
   Green,
   #[choice(value = "pink", label = "Pink")]
   Pink,
   #[choice(value = "purple", label = "Purple")]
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "people",
      title = "People to highlight",
      description = "Their messages show in your highlight color. You can also right-click someone and pick Highlight messages",
      default = "",
      ids = "users"
   )]
   people: String,
   #[setting(
      key = "shade",
      title = "Highlight color",
      description = "The text color their messages get",
      default = Shade::Gold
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
   decorator: Option<Decorator>,
   menu:      Option<Action>,
   hooks:     Vec<Subscription>,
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
   storage::get(PICKED_KEY)
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items().iter().filter_map(|item| item.unsigned()).collect())
      .unwrap_or_default()
}

fn save_picked(picked: &BTreeSet<u64>) {
   let list = picked.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(",");
   if let Err(err) = storage::set(PICKED_KEY, &format!("[{list}]")) {
      write(Level::Warn, &format!("highlight-people: saving: {err:?}"));
      toast("Couldn't save who you highlight");
   }
}

fn apply_options(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.listed = ids_in(&options.people);
      state.color = options.shade.argb();
      if let Some(decorator) = &state.decorator {
         decorator.invalidate(None);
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
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

async fn look_up(messages: Vec<u64>) {
   for message in messages {
      let rows = sql(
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
            decorator.invalidate(Some(message));
         }
      });
   }
}

fn menu_row() -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  "Highlight messages".to_owned(),
         icon:   Some(Icon::Mana("Sparkles".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    vec![Choice {
         label:  "Highlight their messages".to_owned(),
         icon:   None,
         danger: false,
      }],
   }
}

struct HighlightPeople;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Shows messages from people you pick in a color of your choice, so you never miss what they write",
   version: "1.0.1",
   warning: "Saves the IDs of the people you pick on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for HighlightPeople {
   async fn init() -> Result<(), String> {
      let decorator = decorate(Hook::Body.into(), Decoration::MessageContent.name(), 0)?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      match subscribe(Hook::Messages.into(), Event::MessageCreate.name(), all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => write(Level::Info, &format!("highlight-people: no new messages: {err:?}")),
      }
      let menu = add_menu_action(Hook::Menu.into(), MenuTarget::User, &menu_row())
         .inspect_err(|err| write(Level::Info, &format!("highlight-people: no menu row: {}", err.name())))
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

   fn render(tag: Hook, id: u64) -> Option<Rendered> {
      if tag != Hook::Body {
         return None;
      }
      STATE.with_borrow_mut(|state| {
         if state.listed.is_empty() && state.picked.is_empty() {
            return None;
         }
         match state.authors.get(&id) {
            Some(author) if highlighted(state, *author) => Some(Rendered {
               pieces: Vec::new(),
               tint:   Some(state.color),
            }),
            Some(_) => None,
            None => {
               if state.asked.insert(id) {
                  state.waiting.push(id);
                  if state.waiting.len() == 1 {
                     defer(Hook::Load.into(), id);
                  }
               }
               None
            },
         }
      })
   }

   async fn deferred(tag: Hook, _id: u64) {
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

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let json = payload.json();
      let message = json.get("id").and_then(|id| id.unsigned());
      let author = json.get("author").and_then(|author| author.get("id")).and_then(|id| id.unsigned());
      if let (Some(message), Some(author)) = (message, author) {
         remember(message, author);
      }
   }

   fn menu_action_visible(_tag: Hook, _target: MenuTarget, id: u64) -> bool {
      Some(id) != current_user()
   }

   fn menu_children(_tag: Hook, _target: MenuTarget, id: u64) -> Vec<Choice> {
      let on = STATE.with_borrow(|state| highlighted(state, id));
      vec![Choice {
         label:  if on { "Stop highlighting them" } else { "Highlight their messages" }.to_owned(),
         icon:   None,
         danger: false,
      }]
   }

   async fn menu_action(_tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      if STATE.with_borrow(|state| state.listed.contains(&id)) {
         toast("This person is in the plugin settings. Remove them there to stop highlighting");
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
            decorator.invalidate(None);
         }
         added
      });
      toast(if added { "Their messages are highlighted now" } else { "Highlighting is off for them" });
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      apply_options(&options);
   }
}
