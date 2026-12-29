mod cache;
mod friends;

use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use velacord_sdk::{
   Tree,
   app,
   data::{
      self,
      mark,
   },
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   rest::{
      self,
      Method,
   },
   screen::{
      self,
      Note,
   },
   store,
};

const QUIET: &str = "quiet";
const LEAVE_DELAY_MS: u32 = 3_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Groups,
   Relations,
   Added,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Action {
   #[offer(value = "quiet", label = "Keep it quiet until I write there")]
   Quiet,
   #[offer(value = "leave", label = "Leave the group right away")]
   Leave,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "action",
      title = "When a stranger adds you to a group",
      about = "Quiet keeps its messages from notifying you until you write there yourself. Leave takes you out of the group without a message to the others",
      usual = Action::Quiet
   )]
   action: Action,
   #[option(
      key = "notify",
      title = "Tell me",
      about = "Send a notification about the group, with who added you and how many people are in it",
      usual = true
   )]
   notify: bool,
}

#[derive(Default)]
struct State {
   quiet: BTreeSet<u64>,
   hooks: Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_quiet() -> BTreeSet<u64> {
   store::load::<Tree>(QUIET)
      .map(|list| list.items().iter().filter_map(Tree::as_id).collect())
      .unwrap_or_default()
}

fn save_quiet() {
   let list = STATE.with_borrow(|state| {
      state
         .quiet
         .iter()
         .map(|id| format!("\"{id}\""))
         .collect::<Vec<_>>()
         .join(",")
   });
   if let Err(err) = store::write(QUIET, &format!("[{list}]")) {
      app::warn(&format!("stranger-group-guard: saving: {}", err.name()));
   }
}

fn people(json: &Tree) -> Vec<(u64, String)> {
   json
      .at("recipients")
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|person| {
               let id = person.id("id")?;
               let name = ["global_name", "username"]
                  .into_iter()
                  .find_map(|key| person.field(key)?.as_text().filter(|name| !name.is_empty()))
                  .unwrap_or_else(|| "Someone".to_owned());
               Some((id, name))
            })
            .collect()
      })
      .unwrap_or_default()
}

fn strange_group(json: &Tree) -> Option<(u64, Option<u64>, Vec<(u64, String)>)> {
   if json.whole("type") != Some(cache::GROUP_DM) {
      return None;
   }
   if !friends::loaded() {
      return None;
   }
   let me = app::me();
   let id = json.id("id")?;
   let owner = json.id("owner_id");
   if owner == me || owner.is_some_and(friends::is_friend) {
      return None;
   }
   let others = people(json)
      .into_iter()
      .filter(|(person, _)| Some(*person) != me)
      .collect::<Vec<_>>();
   if others.iter().any(|(person, _)| friends::is_friend(*person)) {
      return None;
   }
   Some((id, owner, others))
}

async fn leave(channel: u64) -> bool {
   app::sleep(LEAVE_DELAY_MS).await;
   match rest::send(
      Method::Delete,
      format!("/channels/{channel}?silent=true"),
      None,
   )
   .await
   {
      Ok(response) if response.status < 300 => true,
      Ok(response) => {
         app::warn(&format!(
            "stranger-group-guard: leaving: HTTP {}",
            response.status
         ));
         false
      },
      Err(err) => {
         app::warn(&format!("stranger-group-guard: leaving: {err:?}"));
         false
      },
   }
}

async fn handle_added(json: &Tree) {
   let Some((channel, owner, others)) = strange_group(json) else {
      return;
   };
   let options = Options::load();
   let adder = owner
      .and_then(|owner| {
         others
            .iter()
            .find(|(person, _)| *person == owner)
            .map(|(_, name)| name.clone())
      })
      .unwrap_or_else(|| "Someone".to_owned());
   let count = others.len();
   let size = if count == 1 {
      "1 other person".to_owned()
   } else {
      format!("{count} other people")
   };
   match options.action {
      Action::Quiet => {
         STATE.with_borrow_mut(|state| state.quiet.insert(channel));
         save_quiet();
         if options.notify {
            screen::notify(&Note::new(
               "A stranger added you to a group",
               &format!(
                  "{adder} added you to a group with {size}, none of them your friends. It stays quiet until you write there"
               ),
            ));
         }
      },
      Action::Leave => {
         let left = leave(channel).await;
         if options.notify {
            let body = if left {
               format!(
                  "{adder} added you to a group with {size}, none of them your friends. You left it again"
               )
            } else {
               format!(
                  "{adder} added you to a group with {size}, none of them your friends. Leaving it didn't work, so please leave it yourself"
               )
            };
            screen::notify(&Note::new("A stranger added you to a group", &body));
         }
      },
   }
}

struct StrangerGroupGuard;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "When someone who isn't your friend adds you to a group chat full of strangers, keeps it quiet or leaves it for you",
   warning: "If you choose to leave, it leaves group chats by itself when a stranger adds you. Saves the IDs of the groups it kept quiet on this PC",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerGroupGuard {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = vec![events::listen_first(
         Hook::Messages,
         Event::MessageCreate,
         all,
      )?];
      match events::listen(Hook::Groups, Event::ChannelCreate, all) {
         Ok(held) => hooks.push(held),
         Err(err) => {
            app::note(&format!(
               "stranger-group-guard: no channel events: {}",
               err.name()
            ))
         },
      }
      for event in friends::EVENTS {
         match events::listen(Hook::Relations, event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => {
               app::note(&format!(
                  "stranger-group-guard: no {event} events: {}",
                  err.name()
               ))
            },
         }
      }
      STATE.with_borrow_mut(|state| {
         state.quiet = load_quiet();
         state.hooks = hooks;
      });
      friends::load().await;
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      let json = payload;
      let Some(channel) = json.id("channel_id") else {
         return true;
      };
      if !STATE.with_borrow(|state| state.quiet.contains(&channel)) {
         return true;
      }
      if json
         .at("guild_id")
         .is_some_and(|guild| guild.sort() != data::Kind::Nothing)
      {
         return true;
      }
      let author = json.id("author/id");
      if author.is_some() && author == app::me() {
         app::later(Hook::Added, channel);
         return true;
      }
      if let Some(message) = payload.message() {
         if let Err(err) = message.set_marks(message.marks() | mark::SILENT) {
            app::warn(&format!(
               "stranger-group-guard: making a message quiet: {err:?}"
            ));
         }
      }
      true
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Relations => friends::handle(&payload.name.clone(), &json),
         Hook::Groups => handle_added(&json).await,
         _ => {},
      }
   }

   async fn later(tag: Hook, id: u64) {
      if tag == Hook::Added && STATE.with_borrow_mut(|state| state.quiet.remove(&id)) {
         save_quiet();
      }
   }
}
