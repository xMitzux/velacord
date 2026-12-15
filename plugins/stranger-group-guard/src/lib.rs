mod cache;
mod friends;

use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   discord_write::{
      WriteMethod,
      Write,
      send,
   },
   entities::MessageFlags,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      sleep,
   },
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   rewrite::intercept,
   storage,
   ui::notify,
};
use velacord_sdk::Event;

const QUIET: &str = "quiet";
const LEAVE_DELAY_MS: u32 = 3_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Groups,
   Relations,
   Added,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Action {
   #[choice(value = "quiet", label = "Keep it quiet until I write there")]
   Quiet,
   #[choice(value = "leave", label = "Leave the group right away")]
   Leave,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "action",
      title = "When a stranger adds you to a group",
      description = "Quiet keeps its messages from notifying you until you write there yourself. Leave takes you out of the group without a message to the others",
      default = Action::Quiet
   )]
   action: Action,
   #[setting(
      key = "notify",
      title = "Tell me",
      description = "Send a notification about the group, with who added you and how many people are in it",
      default = true
   )]
   notify: bool,
}

#[derive(Default)]
struct State {
   quiet: BTreeSet<u64>,
   hooks: Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_quiet() -> BTreeSet<u64> {
   storage::get(QUIET)
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items().iter().filter_map(Value::unsigned).collect())
      .unwrap_or_default()
}

fn save_quiet() {
   let list = STATE.with_borrow(|state| state.quiet.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(","));
   if let Err(err) = storage::set(QUIET, &format!("[{list}]")) {
      write(Level::Warn, &format!("stranger-group-guard: saving: {}", err.name()));
   }
}

fn people(json: &Value) -> Vec<(u64, String)> {
   json.get("recipients")
      .map(|list| {
         list.items()
            .iter()
            .filter_map(|person| {
               let id = person.get("id")?.unsigned()?;
               let name = ["global_name", "username"]
                  .into_iter()
                  .find_map(|key| person.get(key)?.text().filter(|name| !name.is_empty()))
                  .unwrap_or_else(|| "Someone".to_owned());
               Some((id, name))
            })
            .collect()
      })
      .unwrap_or_default()
}

fn strange_group(json: &Value) -> Option<(u64, Option<u64>, Vec<(u64, String)>)> {
   if json.get("type").and_then(|kind| kind.integer()) != Some(cache::GROUP_DM) {
      return None;
   }
   if !friends::loaded() {
      return None;
   }
   let me = current_user();
   let id = json.get("id")?.unsigned()?;
   let owner = json.get("owner_id").and_then(|owner| owner.unsigned());
   if owner == me || owner.is_some_and(friends::is_friend) {
      return None;
   }
   let others = people(json).into_iter().filter(|(person, _)| Some(*person) != me).collect::<Vec<_>>();
   if others.iter().any(|(person, _)| friends::is_friend(*person)) {
      return None;
   }
   Some((id, owner, others))
}

async fn leave(channel: u64) -> bool {
   sleep(LEAVE_DELAY_MS).await;
   let request = Write {
      method: WriteMethod::Delete,
      path:   format!("/channels/{channel}?silent=true"),
      body:   None,
   };
   match send(request).await {
      Ok(response) if response.status < 300 => true,
      Ok(response) => {
         write(Level::Warn, &format!("stranger-group-guard: leaving: HTTP {}", response.status));
         false
      },
      Err(err) => {
         write(Level::Warn, &format!("stranger-group-guard: leaving: {err:?}"));
         false
      },
   }
}

async fn handle_added(json: &Value) {
   let Some((channel, owner, others)) = strange_group(json) else {
      return;
   };
   let options = Options::load();
   let adder = owner
      .and_then(|owner| others.iter().find(|(person, _)| *person == owner).map(|(_, name)| name.clone()))
      .unwrap_or_else(|| "Someone".to_owned());
   let count = others.len();
   let size = if count == 1 { "1 other person".to_owned() } else { format!("{count} other people") };
   match options.action {
      Action::Quiet => {
         STATE.with_borrow_mut(|state| state.quiet.insert(channel));
         save_quiet();
         if options.notify {
            notify(
               "A stranger added you to a group",
               Some(&format!(
                  "{adder} added you to a group with {size}, none of them your friends. It stays quiet until you write there"
               )),
               false,
            );
         }
      },
      Action::Leave => {
         let left = leave(channel).await;
         if options.notify {
            let body = if left {
               format!("{adder} added you to a group with {size}, none of them your friends. You left it again")
            } else {
               format!("{adder} added you to a group with {size}, none of them your friends. Leaving it didn't work, so please leave it yourself")
            };
            notify("A stranger added you to a group", Some(&body), false);
         }
      },
   }
}

struct StrangerGroupGuard;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [rewrite, discord_write],
   settings: Options,
   description: "When someone who isn't your friend adds you to a group chat full of strangers, keeps it quiet or leaves it for you",
   warning: "If you choose to leave, it leaves group chats by itself when a stranger adds you. Saves the IDs of the groups it kept quiet on this PC",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerGroupGuard {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![intercept(Hook::Messages.into(), Event::MessageCreate.name(), all)?];
      match subscribe(Hook::Groups.into(), Event::ChannelCreate.name(), all) {
         Ok(held) => hooks.push(held),
         Err(err) => write(Level::Info, &format!("stranger-group-guard: no channel events: {}", err.name())),
      }
      for event in friends::EVENTS {
         match subscribe(Hook::Relations.into(), event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => write(Level::Info, &format!("stranger-group-guard: no {event} events: {}", err.name())),
         }
      }
      STATE.with_borrow_mut(|state| {
         state.quiet = load_quiet();
         state.hooks = hooks;
      });
      friends::load().await;
      Ok(())
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      let json = payload.json();
      let Some(channel) = json.get("channel_id").and_then(|id| id.unsigned()) else {
         return Verdict::Keep;
      };
      if !STATE.with_borrow(|state| state.quiet.contains(&channel)) {
         return Verdict::Keep;
      }
      if json.get("guild_id").is_some_and(|guild| guild.kind() != JsonKind::Null) {
         return Verdict::Keep;
      }
      let author = json.get("author").and_then(|author| author.get("id")).and_then(|id| id.unsigned());
      if author.is_some() && author == current_user() {
         defer(Hook::Added.into(), channel);
         return Verdict::Keep;
      }
      if let Some(message) = payload.message() {
         if let Err(err) = message.set_flags(message.flags() | MessageFlags::SUPPRESS_NOTIFICATIONS) {
            write(Level::Warn, &format!("stranger-group-guard: making a message quiet: {err:?}"));
         }
      }
      Verdict::Keep
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::Relations => friends::handle(&payload.event(), &json),
         Hook::Groups => handle_added(&json).await,
         _ => {},
      }
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag == Hook::Added && STATE.with_borrow_mut(|state| state.quiet.remove(&id)) {
         save_quiet();
      }
   }
}
