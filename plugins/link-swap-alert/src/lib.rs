mod links;

use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
      HashSet,
      VecDeque,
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
      now,
   },
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   ui::{
      Decorator,
      Piece,
      Rendered,
      decorate,
      notify,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
};

const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const GRACE_MS: u64 = 120_000;
const MOST_KEPT: usize = 20_000;
const MOST_MARKED: usize = 1_000;
const AMBER: u32 = 0xFFF0_A020;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Updated,
   Header,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "notify_dms",
      title = "Notify me in DMs",
      description = "Send a notification when a link is swapped in a direct message or group chat",
      default = true
   )]
   notify_dms: bool,
   #[setting(
      key = "bots",
      title = "Also bots",
      description = "Watch messages from bots too. They change their messages often, so this is off by default",
      default = false
   )]
   bots:       bool,
}

#[derive(Default)]
struct State {
   seen:      HashMap<u64, BTreeSet<String>>,
   order:     VecDeque<u64>,
   marked:    HashSet<u64>,
   marks:     VecDeque<u64>,
   decorator: Option<Decorator>,
   hooks:     Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn urls(content: &str) -> BTreeSet<String> {
   links::links_in(content).into_iter().map(|link| link.url.to_lowercase()).collect()
}

fn remember(id: u64, found: BTreeSet<String>) {
   STATE.with_borrow_mut(|state| {
      if state.seen.insert(id, found).is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > MOST_KEPT {
         if let Some(old) = state.order.pop_front() {
            state.seen.remove(&old);
         }
      }
   });
}

fn mark(id: u64) {
   STATE.with_borrow_mut(|state| {
      if state.marked.insert(id) {
         state.marks.push_back(id);
      }
      while state.marks.len() > MOST_MARKED {
         if let Some(old) = state.marks.pop_front() {
            state.marked.remove(&old);
         }
      }
      if let Some(decorator) = &state.decorator {
         decorator.invalidate(Some(id));
      }
   });
}

fn watched(json: &Value, bots: bool) -> Option<u64> {
   let author = json.get("author")?;
   let id = author.get("id")?.unsigned()?;
   if Some(id) == current_user() {
      return None;
   }
   if !bots && (author.get("bot").and_then(|bot| bot.boolean()) == Some(true) || json.get("webhook_id").is_some_and(|hook| hook.kind() != JsonKind::Null)) {
      return None;
   }
   json.get("id")?.unsigned()
}

async fn updated(json: &Value) {
   let options = Options::load();
   let Some(content) = json.get("content").and_then(|content| content.text()) else {
      return;
   };
   let Some(id) = json.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   let fresh = urls(&content);
   let before = STATE.with_borrow(|state| state.seen.get(&id).cloned());
   remember(id, fresh.clone());
   let Some(before) = before else {
      return;
   };
   if watched(json, options.bots).is_none() {
      return;
   }
   let added = fresh.difference(&before).cloned().collect::<Vec<_>>();
   if added.is_empty() {
      return;
   }
   let posted = (id >> 22) + DISCORD_EPOCH;
   if now().saturating_sub(posted) < GRACE_MS {
      return;
   }
   mark(id);
   let private = json.get("guild_id").is_none_or(|guild| guild.kind() == JsonKind::Null);
   if private && options.notify_dms {
      let name = json
         .get("author")
         .and_then(|author| ["global_name", "username"].into_iter().find_map(|key| author.get(key)?.text()))
         .unwrap_or_else(|| "Someone".to_owned());
      let host = links::host_of(&added[0]);
      let minutes = now().saturating_sub(posted) / 60_000;
      notify(
         "A link was swapped",
         Some(&format!("{name} changed a message from {minutes} minutes ago to link to {host}. Look closely before you click")),
         false,
      );
   }
}

struct LinkSwapAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway],
   settings: Options,
   description: "Marks messages whose link was added or changed by an edit after they were posted, a trick to slip a scam link into a message people already trust",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for LinkSwapAlert {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         subscribe(Hook::Created.into(), Event::MessageCreate.name(), all)?,
         subscribe(Hook::Updated.into(), Event::MessageUpdate.name(), all)?,
      ];
      let decorator = match decorate(Hook::Header.into(), Decoration::MessageHeader.name(), 0) {
         Ok(decorator) => Some(decorator),
         Err(err) => {
            write(Level::Info, &format!("link-swap-alert: no header decoration: {}", err.name()));
            None
         },
      };
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.decorator = decorator;
      });
      Ok(())
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      STATE.with_borrow(|state| state.marked.contains(&id)).then(|| Rendered {
         pieces: vec![Piece {
            text:  "link changed after posting".to_owned(),
            color: Some(AMBER),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::Created => {
            if let (Some(id), Some(content)) = (
               json.get("id").and_then(|id| id.unsigned()),
               json.get("content").and_then(|content| content.text()),
            ) {
               remember(id, urls(&content));
            }
         },
         Hook::Updated => updated(&json).await,
         Hook::Header => {},
      }
   }
}
