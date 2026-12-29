mod cache;
mod friends;
mod links;

use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
      VecDeque,
   },
};

use velacord_sdk::{
   Icon,
   Message,
   Tree,
   app,
   data,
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
   screen,
   store,
};

const TRUSTED: &str = "trusted";
const MOST_KEPT: usize = 3000;
const NOTE: &str =
   "\n-# Links locked because this person isn't your friend. Unlock them from the message menu";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Relations,
   Unlock,
   Trust,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "groups",
      title = "Also in group chats",
      about = "Lock links from non-friends in group chats too, not only in direct messages",
      usual = true
   )]
   groups: bool,
   #[option(
      key = "note",
      title = "Explain under the message",
      about = "Add a small line under a message whose links were locked",
      usual = true
   )]
   note:   bool,
}

#[derive(Default)]
struct State {
   originals: HashMap<u64, (u64, String)>,
   order:     VecDeque<u64>,
   trusted:   BTreeSet<u64>,
   hooks:     Vec<Listener>,
   actions:   Vec<Entry>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_trusted() -> BTreeSet<u64> {
   store::load::<Tree>(TRUSTED)
      .map(|list| list.items().iter().filter_map(Tree::as_id).collect())
      .unwrap_or_default()
}

fn save_trusted() {
   let list = STATE.with_borrow(|state| {
      state
         .trusted
         .iter()
         .map(|id| format!("\"{id}\""))
         .collect::<Vec<_>>()
         .join(",")
   });
   if let Err(err) = store::write(TRUSTED, &format!("[{list}]")) {
      app::warn(&format!("stranger-link-lock: saving: {}", err.name()));
   }
}

fn masked_start(text: &str, link_start: usize) -> Option<usize> {
   let before = &text[..link_start];
   if !before.ends_with("](") {
      return None;
   }
   let open = before[..before.len() - 2].rfind('[')?;
   (!before[open..before.len() - 2].contains(']')).then_some(open)
}

fn lock(text: &str) -> Option<String> {
   let found = links::links_in(text);
   if found.is_empty() {
      return None;
   }
   let mut out = String::with_capacity(text.len() + 16);
   let mut last = 0;
   for link in &found {
      if link.start < last || link.url.contains('`') {
         continue;
      }
      if let Some(open) = masked_start(text, link.start).filter(|open| *open >= last) {
         let label = &text[open + 1..link.start - 2];
         let close = if text[link.end..].starts_with(')') {
            link.end + 1
         } else {
            link.end
         };
         out.push_str(&text[last..open]);
         out.push_str(&format!("{label} (`{}`)", link.url));
         last = close;
         continue;
      }
      let (start, end) = if text[..link.start].ends_with('<') && text[link.end..].starts_with('>') {
         (link.start - 1, link.end + 1)
      } else {
         (link.start, link.end)
      };
      if start < last {
         continue;
      }
      out.push_str(&text[last..start]);
      out.push('`');
      out.push_str(&link.url);
      out.push('`');
      last = end;
   }
   out.push_str(&text[last..]);
   (out != text).then_some(out)
}

fn stranger_message(json: &Tree, groups: bool) -> Option<(u64, u64)> {
   if json
      .at("guild_id")
      .is_some_and(|guild| guild.sort() != data::Kind::Nothing)
   {
      return None;
   }
   if !groups && json.whole("channel_type") == Some(cache::GROUP_DM) {
      return None;
   }
   let author = json.id("author/id")?;
   if Some(author) == app::me() || !friends::loaded() || friends::is_friend(author) {
      return None;
   }
   if STATE.with_borrow(|state| state.trusted.contains(&author)) {
      return None;
   }
   Some((json.id("id")?, author))
}

fn remember(id: u64, author: u64, original: String) {
   STATE.with_borrow_mut(|state| {
      if state.originals.insert(id, (author, original)).is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > MOST_KEPT {
         if let Some(old) = state.order.pop_front() {
            state.originals.remove(&old);
         }
      }
   });
}

fn restore(message: &Message, id: u64) -> bool {
   let Some((_, original)) = STATE.with_borrow(|state| state.originals.get(&id).cloned()) else {
      return false;
   };
   let restored = message
      .copy()
      .ok_or_else(|| "this message can't be copied".to_owned())
      .and_then(|copy| {
         copy
            .put_text("content", &original)
            .map_err(|err| format!("{err:?}"))?;
         events::feed(Event::MessageUpdate, &copy.json(false)).map_err(|err| format!("{err:?}"))
      });
   match restored {
      Ok(()) => {
         STATE.with_borrow_mut(|state| state.originals.remove(&id));
         true
      },
      Err(err) => {
         app::warn(&format!("stranger-link-lock: unlocking: {err}"));
         false
      },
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

struct StrangerLinkLock;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Makes links in DMs from people who aren't your friends unclickable until you unlock them, so a quick tap can't open a scam page",
   warning: "Saves the IDs of the people whose links you unlocked, up to 3000, on this PC. Nothing is sent anywhere",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerLinkLock {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = vec![
         events::listen_first(Hook::Messages, Event::MessageCreate, all)?,
         events::listen_first(Hook::Messages, Event::MessageUpdate, all)?,
      ];
      for event in friends::EVENTS {
         match events::listen(Hook::Relations, event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => {
               app::note(&format!(
                  "stranger-link-lock: no {event} events: {}",
                  err.name()
               ))
            },
         }
      }
      let actions = vec![
         menus::add(Hook::Unlock, Menu::Message, &row("Unlock links", "Link"))?,
         menus::add(
            Hook::Trust,
            Menu::Message,
            &row("Always trust their links", "Unblocked"),
         )?,
      ];
      STATE.with_borrow_mut(|state| {
         state.trusted = load_trusted();
         state.hooks = hooks;
         state.actions = actions;
      });
      friends::load().await;
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      let json = payload;
      let options = Options::load();
      let Some((id, author)) = stranger_message(&json, options.groups) else {
         return true;
      };
      let Some(content) = json.text("content") else {
         return true;
      };
      let Some(mut locked) = lock(&content) else {
         return true;
      };
      if options.note {
         locked.push_str(NOTE);
      }
      if payload.put_text("content", &locked).is_ok() {
         remember(id, author, content);
      }
      true
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::Relations {
         friends::handle(&payload.name.clone(), payload);
      }
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      message
         .id("id")
         .is_some_and(|id| STATE.with_borrow(|state| state.originals.contains_key(&id)))
   }

   async fn message_chosen(tag: Hook, _child: Option<u32>, message: &Message) {
      let Some(id) = message.id("id") else {
         return;
      };
      if tag == Hook::Trust {
         let author =
            STATE.with_borrow(|state| state.originals.get(&id).map(|(author, _)| *author));
         if let Some(author) = author {
            STATE.with_borrow_mut(|state| state.trusted.insert(author));
            save_trusted();
         }
      }
      if restore(message, id) {
         screen::toast(if tag == Hook::Trust {
            "Links unlocked. Their links stay clickable from now on"
         } else {
            "Links unlocked"
         });
      } else {
         screen::toast("Couldn't unlock these links");
      }
   }
}
