use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   discord::{
      Interceptor,
      get,
      Method,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::{
      Body,
      Message,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   rewrite::{
      enqueue,
      enqueue_update,
      intercept,
      set_raw_json,
   },
   storage,
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Choice,
      MessageAction,
      add_message_action,
      current_place,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Event,
};

const PICKED_KEY: &str = "blocked";

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "stickers",
      title = "Stickers to hide (sticker IDs)",
      description = "Sticker IDs separated by commas. You can also pick Block this sticker on a message",
      default = ""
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
   hooks:        Vec<Subscription>,
   interceptors: Vec<Interceptor>,
   action:       Option<Action>,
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
   storage::get(PICKED_KEY)
      .and_then(|text| Value::parse(&text))
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| item.text().and_then(|id| id.parse().ok()).or_else(|| item.unsigned()))
            .collect()
      })
      .unwrap_or_default()
}

fn save_picked(picked: &BTreeSet<u64>) {
   let list = picked.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(",");
   if let Err(err) = storage::set(PICKED_KEY, &format!("[{list}]")) {
      write(Level::Warn, &format!("sticker-blocker: saving failed: {err:?}"));
      toast("Couldn't save your blocked stickers");
   }
}

fn blocked(id: u64) -> bool {
   ids_in(&Options::load().stickers).contains(&id) || STATE.with_borrow(|state| state.picked.contains(&id))
}

fn sticker_id(item: &Value) -> Option<u64> {
   item.get("id").and_then(|id| id.text().and_then(|id| id.parse().ok()).or_else(|| id.unsigned()))
}

fn strip(message: &Value) -> bool {
   let mut changed = false;
   for key in ["sticker_items", "stickers"] {
      let Some(list) = message.get(key).filter(|list| list.kind() == Kind::Array) else {
         continue;
      };
      let items = list.items();
      let kept = items
         .iter()
         .filter(|item| !sticker_id(item).is_some_and(blocked))
         .map(Value::to_text)
         .collect::<Vec<_>>();
      if kept.len() != items.len() {
         message.set(key, &format!("[{}]", kept.join(",")));
         changed = true;
      }
   }
   changed
}

fn visible_stickers(message: &Message) -> Vec<u64> {
   message
      .sticker_items()
      .iter()
      .map(|item| item.id)
      .filter(|id| !blocked(*id))
      .collect()
}

fn hide_now(message: &Message) -> Result<(), String> {
   let copy = message.detach().map_err(|err| format!("{err:?}"))?;
   let kept = copy
      .sticker_items()
      .into_iter()
      .filter(|item| !blocked(item.id))
      .collect::<Vec<_>>();
   copy.set_sticker_items(&kept).map_err(|err| format!("{err:?}"))?;
   enqueue_update(&copy).map_err(|err| format!("{err:?}"))
}

async fn show_again() -> bool {
   let Some(channel) = current_place().channel else {
      return false;
   };
   let Ok(response) = get(format!("/channels/{channel}/messages?limit=100")).await else {
      return false;
   };
   if !(200..300).contains(&response.status) {
      return false;
   }
   let Some(list) = Value::parse(&response.body).filter(|list| list.kind() == Kind::Array) else {
      return false;
   };
   for message in list.items() {
      if message.get("sticker_items").is_some_and(|items| !items.items().is_empty()) {
         let _ = enqueue("MESSAGE_UPDATE", &message.to_text());
      }
   }
   true
}

struct StickerBlocker;

#[velacord_sdk::plugin(
   grants: [rewrite, discord_read, discord_write],
   settings: Options,
   tags: Hook,
   description: "Hides stickers you never want to see again, picked from the message menu",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StickerBlocker {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         intercept(Hook::Created.into(), Event::MessageCreate.name(), all)
            .map_err(|err| format!("no message events: {err:?}"))?,
         intercept(Hook::Updated.into(), Event::MessageUpdate.name(), all)
            .map_err(|err| format!("no message events: {err:?}"))?,
      ];
      let interceptors = vec![intercept_responses(Hook::History.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      })];
      let action = add_message_action(Hook::Block.into(), &MessageAction {
         row:         Choice {
            label:  "Block this sticker".to_owned(),
            icon:   Some(Icon::Mana("EyeSlash".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    vec![],
      })
      .map_err(|err| err.name())?;
      let command = register(
         Hook::Unblock.into(),
         "unblockstickers",
         "Shows every sticker again that you blocked from the message menu",
         None,
      )
      .inspect_err(|err| write(Level::Info, &format!("sticker-blocker: no command: {err:?}")))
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

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      let json = payload.json();
      if strip(&json) {
         let _ = set_raw_json(payload, &json.to_text());
      }
      Verdict::Keep
   }

   async fn discord_rewrite_response(
      _tag: Hook,
      _request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if !(200..300).contains(&status) {
         return None;
      }
      let text = body.text()?;
      if !text.contains("sticker") {
         return None;
      }
      let list = Value::parse(&text)?;
      if list.kind() != Kind::Array {
         return None;
      }
      let items = list.items();
      let mut changed = false;
      for message in &items {
         changed |= strip(message);
      }
      changed.then(|| {
         Response {
            status,
            body: format!("[{}]", items.iter().map(Value::to_text).collect::<Vec<_>>().join(",")),
         }
      })
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      !visible_stickers(message).is_empty()
   }

   async fn message_action(_tag: Hook, _child: Option<u32>, message: &Message) {
      let stickers = visible_stickers(message);
      if stickers.is_empty() {
         toast("This message has no sticker to block");
         return;
      }
      STATE.with_borrow_mut(|state| {
         state.picked.extend(stickers.iter().copied());
         save_picked(&state.picked);
      });
      match hide_now(message) {
         Ok(()) => toast("Sticker blocked. You won't see it again"),
         Err(err) => {
            write(Level::Warn, &format!("sticker-blocker: hiding now failed: {err}"));
            toast("Sticker blocked. It disappears the next time this chat loads");
         },
      }
   }

   async fn command(_tag: Hook, _args: String, _place: Place) -> Outcome {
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
         (0, _) => "Only stickers from the plugin settings are blocked. Remove them there".to_owned(),
         (1, _) => "1 sticker unblocked".to_owned(),
         (count, _) => format!("{count} stickers unblocked"),
      };
      toast(&text);
      Outcome::None
   }
}
