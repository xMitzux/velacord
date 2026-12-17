use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
   },
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   discord::{
      self,
      Interceptor,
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
      intercept,
      set_raw_json,
   },
   storage,
   types::Icon,
   ui::{
      Action,
      Choice,
      MessageAction,
      add_message_action,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Event,
   MEDIA_HIDDEN,
};

const HIDDEN_KEY: &str = "hidden";
const MOST_REMEMBERED: usize = 5_000;
const MOST_ORIGINALS: usize = 300;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Updated,
   History,
   Hide,
   Show,
}

#[derive(Default)]
struct State {
   hidden:       BTreeSet<u64>,
   originals:    HashMap<u64, String>,
   hooks:        Vec<Subscription>,
   interceptors: Vec<Interceptor>,
   actions:      Vec<Action>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.text().and_then(|text| text.parse().ok()).or_else(|| value.unsigned())
}

fn load_hidden() -> BTreeSet<u64> {
   storage::get(HIDDEN_KEY)
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items().into_iter().filter_map(|item| id_of(Some(item))).collect())
      .unwrap_or_default()
}

fn save_hidden(hidden: &BTreeSet<u64>) -> bool {
   let list = hidden.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(",");
   match storage::set(HIDDEN_KEY, &format!("[{list}]")) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("hide-media: saving failed: {err:?}"));
         false
      },
   }
}

fn is_hidden(id: u64) -> bool {
   STATE.with_borrow(|state| state.hidden.contains(&id))
}

fn has_items(message: &Value, key: &str) -> bool {
   message
      .get(key)
      .is_some_and(|list| list.kind() == Kind::Array && !list.items().is_empty())
}

fn strip(message: &Value) -> bool {
   let mut changed = false;
   for key in ["attachments", "embeds"] {
      if has_items(message, key) {
         message.set(key, "[]");
         changed = true;
      }
   }
   changed
}

fn strip_if_hidden(message: &Value) -> bool {
   id_of(message.get("id")).is_some_and(is_hidden) && strip(message)
}

fn has_media(message: &Message) -> bool {
   !message.attachments().is_empty() || !message.embeds().is_empty()
}

fn hide(message: &Message) -> Result<(), &'static str> {
   let (Some(id), Some(channel)) = (message.id(), message.channel()) else {
      return Err("Couldn't read this message");
   };
   let original = message.json().to_text();
   let emptied = format!(r#"{{"id":"{id}","channel_id":"{channel}","attachments":[],"embeds":[]}}"#);
   let saved = STATE.with_borrow_mut(|state| {
      state.hidden.insert(id);
      while state.hidden.len() > MOST_REMEMBERED {
         state.hidden.pop_first();
      }
      if state.originals.len() >= MOST_ORIGINALS {
         state.originals.clear();
      }
      state.originals.insert(id, original);
      save_hidden(&state.hidden)
   });
   if let Err(err) = enqueue(Event::MessageUpdate.name(), &emptied) {
      write(Level::Warn, &format!("hide-media: hiding now failed: {err:?}"));
      return Err("Couldn't hide the media right now. It stays hidden the next time this chat loads");
   }
   if !saved {
      return Err("Media hidden for now, but it will show again after a restart");
   }
   Ok(())
}

async fn fetch_original(channel: u64, id: u64) -> Option<String> {
   let response = discord::get(format!("/channels/{channel}/messages?around={id}&limit=1")).await.ok()?;
   if !(200..300).contains(&response.status) {
      return None;
   }
   Value::parse(&response.body)?
      .items()
      .into_iter()
      .find(|message| id_of(message.get("id")) == Some(id))
      .map(|message| message.to_text())
}

async fn show(message: &Message) -> &'static str {
   let (Some(id), Some(channel)) = (message.id(), message.channel()) else {
      return "Couldn't read this message";
   };
   let (saved, original) = STATE.with_borrow_mut(|state| {
      state.hidden.remove(&id);
      (save_hidden(&state.hidden), state.originals.remove(&id))
   });
   if !saved {
      return "Couldn't save that change. Please try again";
   }
   let original = match original {
      Some(original) => Some(original),
      None => fetch_original(channel, id).await,
   };
   let shown = original.is_some_and(|original| {
      enqueue(Event::MessageUpdate.name(), &original)
         .inspect_err(|err| write(Level::Warn, &format!("hide-media: showing now failed: {err:?}")))
         .is_ok()
   });
   if shown {
      "Media shown again"
   } else {
      "Media will show again the next time this chat loads"
   }
}

fn row(label: &str, icon: &str) -> MessageAction {
   MessageAction {
      row:         Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Mana(icon.to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    Vec::new(),
   }
}

struct HideMedia;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [rewrite, discord_write],
   description: "Hides the pictures, videos, files and link previews of single messages on your screen, from the message menu",
   version: "1.0.2",
   warning: "Saves the IDs of the messages whose media you hide on this PC",
   author: "Velacord",
)]
impl Plugin for HideMedia {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         intercept(Hook::Created.into(), Event::MessageCreate.name(), all)
            .map_err(|_| "This Discord version doesn't let plugins change messages".to_owned())?,
         intercept(Hook::Updated.into(), Event::MessageUpdate.name(), all)
            .map_err(|_| "This Discord version doesn't let plugins change messages".to_owned())?,
      ];
      let interceptors = vec![intercept_responses(Hook::History.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      })];
      let actions = vec![
         add_message_action(Hook::Hide.into(), &row("Hide media", "EyeSlash")).map_err(|_| "Couldn't add the Hide media row")?,
         add_message_action(Hook::Show.into(), &row("Show media", "Eye")).map_err(|_| "Couldn't add the Show media row")?,
      ];
      let hidden = load_hidden();
      STATE.with_borrow_mut(|state| {
         state.hidden = hidden;
         state.hooks = hooks;
         state.interceptors = interceptors;
         state.actions = actions;
      });
      Ok(())
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      if !payload.id().is_some_and(is_hidden) {
         return Verdict::Keep;
      }
      let json = payload.json();
      if strip(&json) {
         json.set(MEDIA_HIDDEN, "true");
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
      if !(200..300).contains(&status) || STATE.with_borrow(|state| state.hidden.is_empty()) {
         return None;
      }
      let list = Value::parse(&body.text()?)?;
      if list.kind() != Kind::Array {
         return None;
      }
      let items = list.items();
      let mut changed = false;
      for message in &items {
         changed |= strip_if_hidden(message);
      }
      changed.then(|| {
         Response {
            status,
            body: format!("[{}]", items.iter().map(Value::to_text).collect::<Vec<_>>().join(",")),
         }
      })
   }

   fn action_visible(tag: Hook, message: &Message) -> bool {
      let hidden = message.id().is_some_and(is_hidden);
      match tag {
         Hook::Hide => !hidden && has_media(message),
         Hook::Show => hidden,
         _ => false,
      }
   }

   async fn message_action(tag: Hook, _child: Option<u32>, message: &Message) {
      match tag {
         Hook::Hide => {
            if !has_media(message) {
               toast("This message has no media to hide");
               return;
            }
            match hide(message) {
               Ok(()) => toast("Media hidden on your screen"),
               Err(reason) => toast(reason),
            }
         },
         Hook::Show => toast(show(message).await),
         _ => {},
      }
   }
}
