use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
   },
};

use velacord_sdk::{
   Icon,
   Message,
   Tree,
   app,
   data::{
      Kind,
      MEDIA_HIDDEN,
   },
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
   hooks:        Vec<Listener>,
   interceptors: Vec<rest::Watch>,
   actions:      Vec<Entry>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn id_of(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value
      .as_text()
      .and_then(|text| text.parse().ok())
      .or_else(|| value.as_id())
}

fn load_hidden() -> BTreeSet<u64> {
   store::load::<Tree>(HIDDEN_KEY)
      .map(|list| {
         list
            .items()
            .into_iter()
            .filter_map(|item| id_of(Some(item)))
            .collect()
      })
      .unwrap_or_default()
}

fn save_hidden(hidden: &BTreeSet<u64>) -> bool {
   let list = hidden
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   match store::write(HIDDEN_KEY, &format!("[{list}]")) {
      Ok(()) => true,
      Err(err) => {
         app::warn(&format!("hide-media: saving failed: {err:?}"));
         false
      },
   }
}

fn is_hidden(id: u64) -> bool {
   STATE.with_borrow(|state| state.hidden.contains(&id))
}

fn has_items(message: &Tree, key: &str) -> bool {
   message
      .field(key)
      .is_some_and(|list| list.sort() == Kind::List && !list.items().is_empty())
}

fn strip(message: &Tree) -> bool {
   let mut changed = false;
   for key in ["attachments", "embeds"] {
      if has_items(message, key) {
         message.change(key, "[]");
         changed = true;
      }
   }
   changed
}

fn strip_if_hidden(message: &Tree) -> bool {
   id_of(message.at("id")).is_some_and(is_hidden) && strip(message)
}

fn has_media(message: &Message) -> bool {
   !message.list("attachments").is_empty() || !message.list("embeds").is_empty()
}

fn hide(message: &Message) -> Result<(), &'static str> {
   let (Some(id), Some(channel)) = (message.id("id"), message.channel()) else {
      return Err("Couldn't read this message");
   };
   let original = message.json(false);
   let emptied =
      format!(r#"{{"id":"{id}","channel_id":"{channel}","attachments":[],"embeds":[]}}"#);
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
   if let Err(err) = events::feed(Event::MessageUpdate, &emptied) {
      app::warn(&format!("hide-media: hiding now failed: {err:?}"));
      return Err(
         "Couldn't hide the media right now. It stays hidden the next time this chat loads",
      );
   }
   if !saved {
      return Err("Media hidden for now, but it will show again after a restart");
   }
   Ok(())
}

async fn fetch_original(channel: u64, id: u64) -> Option<String> {
   let response = rest::get(format!("/channels/{channel}/messages?around={id}&limit=1"))
      .await
      .ok()?;
   if !(200..300).contains(&response.status) {
      return None;
   }
   response
      .body
      .tree()?
      .items()
      .into_iter()
      .find(|message| id_of(message.at("id")) == Some(id))
      .map(|message| message.json(false))
}

async fn show(message: &Message) -> &'static str {
   let (Some(id), Some(channel)) = (message.id("id"), message.channel()) else {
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
      events::feed(Event::MessageUpdate, &original)
         .inspect_err(|err| app::warn(&format!("hide-media: showing now failed: {err:?}")))
         .is_ok()
   });
   if shown {
      "Media shown again"
   } else {
      "Media will show again the next time this chat loads"
   }
}

fn row(label: &str, icon: &str) -> Row {
   Row {
      face:       Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Named(icon.to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: true,
      children:   Vec::new(),
   }
}

struct HideMedia;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Hides the pictures, videos, files and link previews of single messages on your screen, from the message menu",
   version: "1.0.2",
   warning: "Saves the IDs of the messages whose media you hide on this PC",
   author: "Velacord",
)]
impl Plugin for HideMedia {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let hooks = vec![
         events::listen_first(Hook::Created, Event::MessageCreate, all)
            .map_err(|_| "This Discord version doesn't let plugins change messages".to_owned())?,
         events::listen_first(Hook::Updated, Event::MessageUpdate, all)
            .map_err(|_| "This Discord version doesn't let plugins change messages".to_owned())?,
      ];
      let interceptors = vec![rest::hold_answers(
         Hook::History,
         &Route::to(Endpoint::Messages).only(Method::Get),
      )];
      let actions = vec![
         menus::add(Hook::Hide, Menu::Message, &row("Hide media", "EyeSlash"))
            .map_err(|_| "Couldn't add the Hide media row")?,
         menus::add(Hook::Show, Menu::Message, &row("Show media", "Eye"))
            .map_err(|_| "Couldn't add the Show media row")?,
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

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      if !payload.id("id").is_some_and(is_hidden) {
         return true;
      }
      if strip(payload) {
         payload.change(MEDIA_HIDDEN, "true");
      }
      true
   }

   async fn held(_tag: Hook, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if !(200..300).contains(&status) || STATE.with_borrow(|state| state.hidden.is_empty()) {
         return None;
      }
      if body.sort() == Kind::List {
         for message in body.items() {
            strip_if_hidden(&message);
         }
      }
      None
   }

   fn message_fits(tag: Hook, message: &Message) -> bool {
      let hidden = message.id("id").is_some_and(is_hidden);
      match tag {
         Hook::Hide => !hidden && has_media(message),
         Hook::Show => hidden,
         _ => false,
      }
   }

   async fn message_chosen(tag: Hook, _child: Option<u32>, message: &Message) {
      match tag {
         Hook::Hide => {
            if !has_media(message) {
               screen::toast("This message has no media to hide");
               return;
            }
            match hide(message) {
               Ok(()) => screen::toast("Media hidden on your screen"),
               Err(reason) => screen::toast(reason),
            }
         },
         Hook::Show => screen::toast(show(message).await),
         _ => {},
      }
   }
}
