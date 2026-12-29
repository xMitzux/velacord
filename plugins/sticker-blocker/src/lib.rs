use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use velacord_sdk::{
   Icon,
   Message,
   Tree,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   data::Kind,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
   store,
};

const PICKED_KEY: &str = "blocked";

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "stickers",
      title = "Stickers to hide (sticker IDs)",
      about = "Sticker IDs separated by commas. You can also pick Block this sticker on a message",
      usual = ""
   )]
   stickers: String,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Updated,
   History,
   Block,
   Unblock,
}

#[derive(Default)]
struct State {
   picked:       BTreeSet<u64>,
   hooks:        Vec<Listener>,
   interceptors: Vec<rest::Watch>,
   action:       Option<Entry>,
   command:      Option<Command>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .collect()
}

fn load_picked() -> BTreeSet<u64> {
   store::load::<Tree>(PICKED_KEY)
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| {
               item
                  .as_text()
                  .and_then(|id| id.parse().ok())
                  .or_else(|| item.as_id())
            })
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
      app::warn(&format!("sticker-blocker: saving failed: {err:?}"));
      screen::toast("Couldn't save your blocked stickers");
   }
}

fn blocked(id: u64) -> bool {
   ids_in(&Options::load().stickers).contains(&id)
      || STATE.with_borrow(|state| state.picked.contains(&id))
}

fn sticker_id(item: &Tree) -> Option<u64> {
   item.at("id").and_then(|id| {
      id.as_text()
         .and_then(|id| id.parse().ok())
         .or_else(|| id.as_id())
   })
}

fn strip(message: &Tree) -> bool {
   let mut changed = false;
   for key in ["sticker_items", "stickers"] {
      let Some(list) = message.field(key).filter(|list| list.sort() == Kind::List) else {
         continue;
      };
      let items = list.items();
      let kept = items
         .iter()
         .filter(|item| !sticker_id(item).is_some_and(blocked))
         .map(|it| it.json(false))
         .collect::<Vec<_>>();
      if kept.len() != items.len() {
         message.change(key, &format!("[{}]", kept.join(",")));
         changed = true;
      }
   }
   changed
}

fn visible_stickers(message: &Message) -> Vec<u64> {
   message
      .list("sticker_items")
      .iter()
      .filter_map(|item| item.id("id"))
      .filter(|id| !blocked(*id))
      .collect()
}

fn hide_now(message: &Message) -> Result<(), String> {
   let copy = message.copy().ok_or("this message can't be copied")?;
   let kept = copy
      .list("sticker_items")
      .iter()
      .filter(|item| !item.id("id").is_some_and(blocked))
      .map(|item| item.json(false))
      .collect::<Vec<_>>();
   copy
      .put("sticker_items", &format!("[{}]", kept.join(",")))
      .map_err(|err| format!("{err:?}"))?;
   events::feed(Event::MessageUpdate, &copy.json(false)).map_err(|err| format!("{err:?}"))
}

async fn show_again() -> bool {
   let Some(channel) = screen::here().channel else {
      return false;
   };
   let Ok(response) = rest::get(format!("/channels/{channel}/messages?limit=100")).await else {
      return false;
   };
   if !(200..300).contains(&response.status) {
      return false;
   }
   let Some(list) = response
      .body
      .tree()
      .filter(|list| list.sort() == Kind::List)
   else {
      return false;
   };
   for message in list.items() {
      if message
         .at("sticker_items")
         .is_some_and(|items| !items.items().is_empty())
      {
         let _ = events::feed("MESSAGE_UPDATE", &message.json(false));
      }
   }
   true
}

struct StickerBlocker;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Hides stickers you never want to see again, picked from the message menu",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StickerBlocker {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let hooks = vec![
         events::listen_first(Hook::Created, Event::MessageCreate, all)
            .map_err(|err| format!("no message events: {err:?}"))?,
         events::listen_first(Hook::Updated, Event::MessageUpdate, all)
            .map_err(|err| format!("no message events: {err:?}"))?,
      ];
      let interceptors = vec![rest::hold_answers(
         Hook::History,
         &Route::to(Endpoint::Messages).only(Method::Get),
      )];
      let action = menus::add(Hook::Block, Menu::Message, &Row {
         face:       Choice {
            label:  "Block this sticker".to_owned(),
            icon:   Some(Icon::Named("EyeSlash".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })?;
      let command = commands::add(
         Hook::Unblock,
         "unblockstickers",
         "Shows every sticker again that you blocked from the message menu",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("sticker-blocker: no command: {err:?}")))
      .ok();
      let picked = load_picked();
      STATE.with_borrow_mut(|state| {
         state.picked = picked;
         state.hooks = hooks;
         state.interceptors = interceptors;
         state.action = Some(action);
         state.command = command;
      });
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      strip(payload);
      true
   }

   async fn held(_tag: Hook, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if !(200..300).contains(&status) {
         return None;
      }
      if body.sort() == Kind::List {
         for message in body.items() {
            strip(&message);
         }
      }
      None
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      !visible_stickers(message).is_empty()
   }

   async fn message_chosen(_tag: Hook, _child: Option<u32>, message: &Message) {
      let stickers = visible_stickers(message);
      if stickers.is_empty() {
         screen::toast("This message has no sticker to block");
         return;
      }
      STATE.with_borrow_mut(|state| {
         state.picked.extend(stickers.iter().copied());
         save_picked(&state.picked);
      });
      match hide_now(message) {
         Ok(()) => screen::toast("Sticker blocked. You won't see it again"),
         Err(err) => {
            app::warn(&format!("sticker-blocker: hiding now failed: {err}"));
            screen::toast("Sticker blocked. It disappears the next time this chat loads");
         },
      }
   }

   async fn run(_tag: Hook, _call: Call) -> commands::Answer {
      let count = STATE.with_borrow_mut(|state| {
         let count = state.picked.len();
         state.picked.clear();
         save_picked(&state.picked);
         count
      });
      let in_settings = ids_in(&Options::load().stickers).len();
      if count > 0 {
         show_again().await;
      }
      let text = match (count, in_settings) {
         (0, 0) => "You have no blocked stickers".to_owned(),
         (0, _) => {
            "Only stickers from the plugin settings are blocked. Remove them there".to_owned()
         },
         (1, _) => "1 sticker unblocked".to_owned(),
         (count, _) => format!("{count} stickers unblocked"),
      };
      screen::toast(&text);
      commands::Answer::Nothing
   }
}
