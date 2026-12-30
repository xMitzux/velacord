use std::collections::BTreeSet;

use velacord_sdk::{
   Hold,
   Message,
   Tree,
   app,
   commands,
   commands::{
      Call,
      Slash,
   },
   data::Kind,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   menus,
   menus::{
      Menu,
      Row,
   },
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
   stay,
   store,
};

const PICKED_KEY: &str = "blocked";

velacord_sdk::options! {
   stickers = line,
      "Stickers to hide (sticker IDs)",
      "Sticker IDs separated by commas. You can also pick Block this sticker on a message";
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
   picked: BTreeSet<u64>,
}

velacord_sdk::memory! {
   STATE: State;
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

fn id_on_sticker(item: &Tree) -> Option<u64> {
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
         .filter(|item| !id_on_sticker(item).is_some_and(blocked))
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
      events::listen_first(Hook::Created, Event::MessageCreate, all).needed("no message events")?;
      events::listen_first(Hook::Updated, Event::MessageUpdate, all).needed("no message events")?;
      stay(rest::hold_answers(
         Hook::History,
         &Route::to(Endpoint::Messages).only(Method::Get),
      ));
      menus::add(
         Hook::Block,
         Menu::Message,
         &Row::new("Block this sticker", "EyeSlash").asking(),
      )
      .hold()?;
      Slash::new(
         "unblockstickers",
         "Shows every sticker again that you blocked from the message menu",
      )
      .offer(Hook::Unblock);
      let picked = load_picked();
      STATE.with_borrow_mut(|state| {
         state.picked = picked;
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
      let stands_in_settings = ids_in(&Options::load().stickers).len();
      if count > 0 {
         show_again().await;
      }
      let text = match (count, stands_in_settings) {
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
