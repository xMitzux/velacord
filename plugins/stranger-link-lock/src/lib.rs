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

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   entities::Message,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   rewrite::{
      enqueue_update,
      intercept,
      set_content,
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
use velacord_sdk::Event;

const TRUSTED: &str = "trusted";
const MOST_KEPT: usize = 3000;
const NOTE: &str = "\n-# Links locked because this person isn't your friend. Unlock them from the message menu";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Relations,
   Unlock,
   Trust,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "groups",
      title = "Also in group chats",
      description = "Lock links from non-friends in group chats too, not only in direct messages",
      default = true
   )]
   groups: bool,
   #[setting(
      key = "note",
      title = "Explain under the message",
      description = "Add a small line under a message whose links were locked",
      default = true
   )]
   note:   bool,
}

#[derive(Default)]
struct State {
   originals: HashMap<u64, (u64, String)>,
   order:     VecDeque<u64>,
   trusted:   BTreeSet<u64>,
   hooks:     Vec<Subscription>,
   actions:   Vec<Action>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_trusted() -> BTreeSet<u64> {
   storage::get(TRUSTED)
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items().iter().filter_map(Value::unsigned).collect())
      .unwrap_or_default()
}

fn save_trusted() {
   let list = STATE.with_borrow(|state| state.trusted.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(","));
   if let Err(err) = storage::set(TRUSTED, &format!("[{list}]")) {
      write(Level::Warn, &format!("stranger-link-lock: saving: {}", err.name()));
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
         let close = if text[link.end..].starts_with(')') { link.end + 1 } else { link.end };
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

fn stranger_message(json: &Value, groups: bool) -> Option<(u64, u64)> {
   if json.get("guild_id").is_some_and(|guild| guild.kind() != JsonKind::Null) {
      return None;
   }
   if !groups && json.get("channel_type").and_then(|kind| kind.integer()) == Some(cache::GROUP_DM) {
      return None;
   }
   let author = json.get("author")?.get("id")?.unsigned()?;
   if Some(author) == current_user() || !friends::loaded() || friends::is_friend(author) {
      return None;
   }
   if STATE.with_borrow(|state| state.trusted.contains(&author)) {
      return None;
   }
   Some((json.get("id")?.unsigned()?, author))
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
      .detach()
      .map_err(|err| format!("{err:?}"))
      .and_then(|copy| {
         copy.set_content(&original).map_err(|err| format!("{err:?}"))?;
         enqueue_update(&copy).map_err(|err| format!("{err:?}"))
      });
   match restored {
      Ok(()) => {
         STATE.with_borrow_mut(|state| state.originals.remove(&id));
         true
      },
      Err(err) => {
         write(Level::Warn, &format!("stranger-link-lock: unlocking: {err}"));
         false
      },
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

struct StrangerLinkLock;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [rewrite],
   settings: Options,
   description: "Makes links in DMs from people who aren't your friends unclickable until you unlock them, so a quick tap can't open a scam page",
   warning: "Saves the IDs of the people whose links you unlocked, up to 3000, on this PC. Nothing is sent anywhere",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerLinkLock {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![
         intercept(Hook::Messages.into(), Event::MessageCreate.name(), all)?,
         intercept(Hook::Messages.into(), Event::MessageUpdate.name(), all)?,
      ];
      for event in friends::EVENTS {
         match subscribe(Hook::Relations.into(), event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => write(Level::Info, &format!("stranger-link-lock: no {event} events: {}", err.name())),
         }
      }
      let actions = vec![
         add_message_action(Hook::Unlock.into(), &row("Unlock links", "Link"))?,
         add_message_action(Hook::Trust.into(), &row("Always trust their links", "Unblocked"))?,
      ];
      STATE.with_borrow_mut(|state| {
         state.trusted = load_trusted();
         state.hooks = hooks;
         state.actions = actions;
      });
      friends::load().await;
      Ok(())
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      let json = payload.json();
      let options = Options::load();
      let Some((id, author)) = stranger_message(&json, options.groups) else {
         return Verdict::Keep;
      };
      let Some(content) = json.get("content").and_then(|content| content.text()) else {
         return Verdict::Keep;
      };
      let Some(mut locked) = lock(&content) else {
         return Verdict::Keep;
      };
      if options.note {
         locked.push_str(NOTE);
      }
      if set_content(payload, &locked).is_ok() {
         remember(id, author, content);
      }
      Verdict::Keep
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      if tag == Hook::Relations {
         friends::handle(&payload.event(), &payload.json());
      }
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      message.id().is_some_and(|id| STATE.with_borrow(|state| state.originals.contains_key(&id)))
   }

   async fn message_action(tag: Hook, _child: Option<u32>, message: &Message) {
      let Some(id) = message.id() else {
         return;
      };
      if tag == Hook::Trust {
         let author = STATE.with_borrow(|state| state.originals.get(&id).map(|(author, _)| *author));
         if let Some(author) = author {
            STATE.with_borrow_mut(|state| state.trusted.insert(author));
            save_trusted();
         }
      }
      if restore(message, id) {
         toast(if tag == Hook::Trust { "Links unlocked. Their links stay clickable from now on" } else { "Links unlocked" });
      } else {
         toast("Couldn't unlock these links");
      }
   }
}
