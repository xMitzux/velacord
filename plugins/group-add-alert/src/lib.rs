use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   Tree,
   app,
   events,
   events::{
      Event,
      Heard,
   },
   names,
   past,
   screen,
   screen::Note,
};

const GROUP_CHAT: u64 = 3;
const RECIPIENT_ADD: u64 = 1;
const WAIT_FOR_ADDER_MS: u32 = 3_000;
const KNOWN_LIMIT: usize = 5_000;
const NAMES_SHOWN: usize = 3;

velacord_sdk::options! {
   when_all_friends = switch(on),
      "Also when everyone is a friend",
      "Notify even if every other member of the group is your friend";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Load,
   ChannelCreate,
   Messages,
   Announce,
}

struct Pending {
   name:    Option<String>,
   owner:   Option<u64>,
   members: Vec<(u64, Option<String>)>,
   adder:   Option<(u64, Option<String>)>,
}

#[derive(Default)]
struct State {
   me:      Option<u64>,
   known:   HashSet<u64>,
   pending: HashMap<u64, Pending>,
}

velacord_sdk::memory! {
   STATE: State;
}

async fn learn_known() {
   let query = "SELECT k FROM channels WHERE json_extract(CAST(v AS TEXT), '$.type') = 3";
   match past::ask(query, Vec::new()).await {
      Ok(groups) => {
         let ids = groups.rows.iter().filter_map(|row| row.pair(0));
         STATE.with_borrow_mut(|state| state.known.extend(ids.map(|(_, id)| id)));
      },
      Err(err) => app::warn(&format!("groups can't be read: {err}")),
   }
}

async fn its_name(user: u64, known: Option<String>) -> String {
   match known {
      Some(name) => name,
      None => names::person(user).await,
   }
}

fn members_of(channel: &Tree, me: Option<u64>) -> Vec<(u64, Option<String>)> {
   let mut members = Vec::new();
   if let Some(recipients) = channel.at("recipients") {
      for recipient in recipients.items() {
         if let Some(id) = recipient.as_id() {
            members.push((id, None));
         } else if let Some(id) = recipient.id("id") {
            members.push((id, names::of(&recipient)));
         }
      }
   }
   if let Some(ids) = channel.at("recipient_ids") {
      for id in ids.items().iter().filter_map(Tree::as_id) {
         if !members.iter().any(|(known, _)| *known == id) {
            members.push((id, None));
         }
      }
   }
   members.retain(|(id, _)| Some(*id) != me);
   members
}

async fn announce(channel: u64) {
   app::sleep(WAIT_FOR_ADDER_MS).await;
   let Some(pending) = STATE.with_borrow_mut(|state| state.pending.remove(&channel)) else {
      return;
   };
   let friends = names::friends().await.unwrap_or_default();
   let strangers = pending
      .members
      .iter()
      .filter(|(id, _)| !friends.contains(id))
      .count();
   if strangers == 0 && !Options::load().when_all_friends {
      return;
   }
   let title = match pending.adder.clone() {
      Some((id, name)) => format!("{} added you to a group", its_name(id, name).await),
      None => "You were added to a group".to_owned(),
   };
   let mut names = Vec::new();
   for (id, name) in pending.members.iter().take(NAMES_SHOWN) {
      names.push(its_name(*id, name.clone()).await);
   }
   let more = pending.members.len().saturating_sub(NAMES_SHOWN);
   let mut group = match pending.name.filter(|name| !name.trim().is_empty()) {
      Some(name) => format!("\"{name}\" with "),
      None => "A group chat with ".to_owned(),
   };
   group.push_str(&names.join(", "));
   if more > 0 {
      group.push_str(&format!(" and {more} more"));
   }
   let owner = match (pending.adder.as_ref().map(|(id, _)| *id), pending.owner) {
      (None, Some(owner)) => format!(" It was started by {}.", its_name(owner, None).await),
      _ => String::new(),
   };
   let verdict = match strangers {
      0 => "Everyone in it is your friend.".to_owned(),
      1 => "1 person in it is not your friend. Be careful with links and files from people you don't know.".to_owned(),
      many => format!(
         "{many} people in it are not your friends. Be careful with links and files from people you don't know."
      ),
   };
   screen::notify(&Note::new(&title, &format!("{group}.{owner} {verdict}")));
}

struct GroupAddAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Notifies you when someone adds you to a group chat, with who did it and how many strangers are in it",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for GroupAddAlert {
   async fn start() -> Result<(), String> {
      events::watch([
         (Hook::ChannelCreate, Event::ChannelCreate),
         (Hook::Messages, Event::MessageCreate),
      ]);
      STATE.with_borrow_mut(|state| {
         state.me = app::me();
      });
      app::later(Hook::Load, 0);
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      if tag == Hook::Load {
         learn_known().await;
      } else {
         announce(id).await;
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::ChannelCreate => {
            if json.id("type") != Some(GROUP_CHAT) {
               return;
            }
            let Some(channel) = json.id("id") else {
               return;
            };
            let owner = json.id("owner_id");
            let me = STATE.with_borrow(|state| state.me);
            let fresh = STATE.with_borrow_mut(|state| {
               if state.known.len() >= KNOWN_LIMIT {
                  state.known.clear();
               }
               state.known.insert(channel)
            });
            if !fresh || (owner.is_some() && owner == me) {
               return;
            }
            let pending = Pending {
               name: json.text("name"),
               owner,
               members: members_of(&json, me),
               adder: None,
            };
            STATE.with_borrow_mut(|state| state.pending.insert(channel, pending));
            app::later(Hook::Announce, channel);
         },
         Hook::Messages => {
            if json.id("type") != Some(RECIPIENT_ADD) {
               return;
            }
            let Some(channel) = payload.channel().or_else(|| json.channel()) else {
               return;
            };
            let Some(author) = json.at("author") else {
               return;
            };
            let Some(adder) = author.id("id") else {
               return;
            };
            let name = names::of(&author);
            STATE.with_borrow_mut(|state| {
               let me = state.me;
               if Some(adder) == me {
                  state.pending.remove(&channel);
                  return;
               }
               if let Some(pending) = state.pending.get_mut(&channel) {
                  let mentions_me = json.at("mentions").is_none_or(|mentions| {
                     mentions
                        .items()
                        .iter()
                        .any(|user| user.id("id").or_else(|| user.as_id()) == me)
                  });
                  if mentions_me {
                     pending.adder = Some((adder, name));
                  }
               }
            });
         },
         _ => {},
      }
   }
}
