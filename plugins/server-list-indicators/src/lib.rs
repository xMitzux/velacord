use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord_sdk::{
   Spot,
   Tree,
   Trouble,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   past::{
      self,
      Cell,
   },
   screen::{
      self,
      Shown,
      Slot,
   },
   view::{
      self,
      Button,
      ButtonLook,
      Node,
      Part,
   },
};

const FRIENDS: u32 = 1;
const SERVERS: u32 = 2;
const READY: u32 = 3;
const PRESENCES: u32 = 4;
const PRESENCE: u32 = 5;
const RELATIONSHIP: u32 = 6;
const RECOUNT: u32 = 7;

const PRESENCE_UPDATE: &str = "PRESENCE_UPDATE";
const FRIEND: i64 = 1;
const RECOUNT_MS: u32 = 30_000;
const SAVING_MS: u32 = 3_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Mode {
   #[offer(value = "friends", label = "Online friends")]
   Friends,
   #[offer(value = "servers", label = "Servers")]
   Servers,
   #[offer(value = "both", label = "Online friends and servers")]
   Both,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "mode",
      title = "Show in server list",
      about = "The number under Home: friends who are online, servers you are in, or both. A click on a number counts again",
      usual = Mode::Friends
   )]
   mode: Mode,
}

struct Counter {
   node:     Node,
   label:    String,
   _mounted: Shown,
}

impl Counter {
   fn show(tag: u32, label: String) -> Result<Self, Trouble> {
      let node = Node::new(tag, &face(&label))?;
      let mounted = screen::place(Slot::ServerList, &node)?;
      Ok(Self {
         node,
         label,
         _mounted: mounted,
      })
   }

   fn relabel(&mut self, label: String) {
      if self.label == label {
         return;
      }
      match self.node.change(&face(&label)) {
         Ok(()) => self.label = label,
         Err(err) => {
            app::warn(&format!(
               "the number under Home can't change: {}",
               err.name()
            ));
         },
      }
   }
}

#[derive(Default)]
struct State {
   friends:         HashSet<u64>,
   online:          HashSet<u64>,
   presences_known: bool,
   foreign_login:   bool,
   servers:         Option<usize>,
   friend_counter:  Option<Counter>,
   server_counter:  Option<Counter>,
   round:           u64,
   listeners:       Vec<Listener>,
}

impl State {
   fn friends_label(&self) -> String {
      if self.presences_known {
         format!("{} on", self.friends.intersection(&self.online).count())
      } else {
         "? on".to_owned()
      }
   }

   fn servers_label(&self) -> String {
      self
         .servers
         .map_or_else(|| "? srv".to_owned(), |count| format!("{count} srv"))
   }

   fn relabel(&mut self) {
      let (friends, servers) = (self.friends_label(), self.servers_label());
      if let Some(counter) = &mut self.friend_counter {
         counter.relabel(friends);
      }
      if let Some(counter) = &mut self.server_counter {
         counter.relabel(servers);
      }
   }

   fn login(&mut self, friends_online: HashSet<u64>) {
      if !self.foreign_login {
         let friends = &self.friends;
         self.online.retain(|user| !friends.contains(user));
      }
      self.online.extend(friends_online);
      self.presences_known = true;
      self.relabel();
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn face(label: &str) -> Part {
   Part::Button(Button {
      label:    label.to_owned(),
      icon:     None,
      look:     ButtonLook::Bare,
      active:   false,
      disabled: false,
   })
}

fn place_counters(mode: Mode) -> Result<(), Trouble> {
   STATE.with_borrow_mut(|state| {
      state.friend_counter = None;
      state.server_counter = None;
      if mode != Mode::Servers {
         state.friend_counter = Some(Counter::show(FRIENDS, state.friends_label())?);
      }
      if mode != Mode::Friends {
         state.server_counter = Some(Counter::show(SERVERS, state.servers_label())?);
      }
      state.round += 1;
      app::later(RECOUNT, state.round);
      Ok(())
   })
}

fn number_in(cell: &Cell) -> Option<u64> {
   match cell {
      Cell::Whole(number) => u64::try_from(*number).ok(),
      Cell::Text(text) => text.parse().ok(),
      Cell::Bytes(bytes) => std::str::from_utf8(bytes).ok()?.parse().ok(),
      Cell::Nothing | Cell::Number(_) => None,
   }
}

async fn first_column(query: &str) -> Option<Vec<u64>> {
   match past::ask(query.to_owned(), Vec::new()).await {
      Ok(found) => {
         Some(
            found
               .rows
               .iter()
               .filter_map(|row| number_in(row.first()?))
               .collect(),
         )
      },
      Err(err) => {
         app::warn(&format!("Discord's saved data can't be read: {err}"));
         None
      },
   }
}

async fn count_friends() {
   let friends =
      first_column("SELECT k FROM relationships WHERE json_extract(CAST(v AS TEXT), '$.type') = 1")
         .await;
   if let Some(friends) = friends {
      STATE.with_borrow_mut(|state| {
         state.friends = friends.into_iter().collect();
         state.relabel();
      });
   }
}

async fn count_servers() {
   let servers = first_column("SELECT k FROM guilds").await;
   if let Some(servers) = servers {
      STATE.with_borrow_mut(|state| {
         state.servers = Some(servers.len());
         state.relabel();
      });
   }
}

fn person_in(json: &Tree) -> Option<u64> {
   json
      .at("user_id")
      .or_else(|| json.at("user")?.at("id"))
      .or_else(|| json.at("id"))?
      .as_id()
}

fn is_online(presence: &Tree) -> bool {
   presence
      .text("status")
      .is_some_and(|status| status != "offline" && status != "invisible")
}

fn is_friend(relationship: &Tree) -> bool {
   relationship.whole("type") == Some(FRIEND)
}

fn logged_in(ready: &Tree) {
   let account = ready.at("user").as_ref().and_then(person_in);
   let front = app::me();
   let foreign = front.is_some() && account != front;
   let friends = ready
      .at("relationships")
      .filter(|_| !foreign)
      .map(|relationships| {
         relationships
            .items()
            .iter()
            .filter(|relationship| is_friend(relationship))
            .filter_map(person_in)
            .collect::<HashSet<u64>>()
      });
   STATE.with_borrow_mut(|state| {
      state.foreign_login = foreign;
      if let Some(friends) = friends {
         state.friends = friends;
         state.relabel();
      }
   });
}

fn presences_arrived(supplement: &Tree) {
   let friends = supplement
      .at("merged_presences")
      .and_then(|merged| merged.at("friends"));
   let Some(friends) = friends else {
      return;
   };
   let online = friends
      .items()
      .iter()
      .filter(|presence| is_online(presence))
      .filter_map(person_in)
      .collect();
   STATE.with_borrow_mut(|state| state.login(online));
}

fn presence_changed(presence: &Tree) {
   let Some(user) = person_in(presence) else {
      return;
   };
   let online = is_online(presence);
   STATE.with_borrow_mut(|state| {
      let changed = if online {
         state.online.insert(user)
      } else {
         state.online.remove(&user)
      };
      if changed {
         state.relabel();
      }
   });
}

struct ServerListIndicators;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Shows a small number under Home in the server list: how many friends are online, how many servers you are in, or both (desktop app)",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ServerListIndicators {
   async fn start() -> Result<(), String> {
      count_friends().await;
      place_counters(Options::load().mode).map_err(|err| {
         format!(
            "There is no room under Home in this Discord version: {}",
            err.name()
         )
      })?;
      let everywhere = Only::ALL;
      let listeners = vec![
         events::listen(READY, Event::Ready, everywhere)?,
         events::listen(PRESENCES, Event::ReadySupplemental, everywhere)?,
         events::listen(PRESENCE, PRESENCE_UPDATE, everywhere)?,
         events::listen(RELATIONSHIP, Event::RelationshipAdd, everywhere)?,
         events::listen(RELATIONSHIP, Event::RelationshipUpdate, everywhere)?,
         events::listen(RELATIONSHIP, Event::RelationshipRemove, everywhere)?,
      ];
      STATE.with_borrow_mut(|state| state.listeners = listeners);
      Ok(())
   }

   async fn touched(tag: u32, event: view::Touch, _place: Spot) {
      if !matches!(event, view::Touch::Pressed) {
         return;
      }
      if tag == FRIENDS {
         count_friends().await;
      } else {
         count_servers().await;
      }
   }

   async fn heard(tag: u32, payload: &Heard) {
      match tag {
         READY => logged_in(payload),
         PRESENCES => presences_arrived(payload),
         PRESENCE if payload.guild().is_none() => presence_changed(payload),
         RELATIONSHIP => {
            app::sleep(SAVING_MS).await;
            count_friends().await;
         },
         _ => {},
      }
   }

   async fn later(_tag: u32, round: u64) {
      while STATE.with_borrow(|state| state.round == round && state.server_counter.is_some()) {
         count_servers().await;
         app::sleep(RECOUNT_MS).await;
      }
   }

   async fn account(_user: u64) {
      count_friends().await;
      count_servers().await;
   }

   async fn changed(_key: OptionsKey, options: Options) {
      if let Err(err) = place_counters(options.mode) {
         app::warn(&format!(
            "the numbers under Home can't be shown: {}",
            err.name()
         ));
      }
   }
}
