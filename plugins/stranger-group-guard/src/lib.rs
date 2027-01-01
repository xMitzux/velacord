mod friends;

use std::collections::BTreeSet;

use velacord_sdk::{
   Hold,
   Tree,
   app,
   data,
   data::mark,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   names,
   rest,
   rest::Method,
   screen,
   screen::Note,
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

velacord_sdk::options! {
   action = one_of Action {
      *Quiet "Keep it quiet until I write there",
      Leave "Leave the group right away",
   },
      "When a stranger adds you to a group",
      "Quiet keeps its messages from notifying you until you write there yourself. Leave takes you out of the group without a message to the others";

   notify = switch(on),
      "Tell me",
      "Send a notification about the group, with who added you and how many people are in it";
}

#[derive(Default)]
struct State {
   quiet: BTreeSet<u64>,
}

velacord_sdk::memory! {
   STATE: State;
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
                  .find_map(|key| person.text(key).filter(|name| !name.is_empty()))
                  .unwrap_or_else(|| "Someone".to_owned());
               Some((id, name))
            })
            .collect()
      })
      .unwrap_or_default()
}

fn strange_group(json: &Tree) -> Option<(u64, Option<u64>, Vec<(u64, String)>)> {
   if json.whole("type") != Some(names::GROUP_CHAT) {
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
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerGroupGuard {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen_first(Hook::Messages, Event::MessageCreate, all).hold()?;
      events::listen(Hook::Groups, Event::ChannelCreate, all).offer("no channel events");
      events::watch(friends::EVENTS.map(|event| (Hook::Relations, event)));
      STATE.with_borrow_mut(|state| {
         state.quiet = load_quiet();
      });
      friends::load().await;
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      let json = payload;
      let Some(channel) = json.channel() else {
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
      let author = json.author();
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
         Hook::Relations => friends::handle(&payload.name, &json),
         Hook::Groups => handle_added(&json).await,
         _ => {},
      }
   }

   async fn later(tag: Hook, id: u64) {
      if tag == Hook::Added && STATE.with_borrow_mut(|state| state.quiet.remove(&id)) {
         save_quiet();
      }
   }

   async fn account(_user: u64) {
      friends::load().await;
   }
}
