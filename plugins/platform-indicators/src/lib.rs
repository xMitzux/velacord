mod devices;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Tree,
   app::{
      self,
   },
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Place,
   },
   past::{
      self,
      Cell,
   },
   rest::{
      self,
      Method,
      Request,
      Route,
      Target,
   },
   web,
};

use crate::devices::Online;

const MOST_PEOPLE: usize = 20_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Members,
   Headers,
   Profile,
   Presence,
   Presences,
   Chunk,
   SignIn,
   List,
   Sessions,
   Message,
   ReadBots,
}

const EVENTS: [(Hook, &str); 7] = [
   (Hook::Presence, "PRESENCE_UPDATE"),
   (Hook::Presences, "PRESENCES_REPLACE"),
   (Hook::Chunk, "GUILD_MEMBERS_CHUNK"),
   (Hook::SignIn, "READY_SUPPLEMENTAL"),
   (Hook::List, "GUILD_MEMBER_LIST_UPDATE"),
   (Hook::Sessions, "SESSIONS_REPLACE"),
   (Hook::Message, "MESSAGE_CREATE"),
];

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "memberList",
      title = "Show in the member list",
      about = "The devices after a name in the member list and in your list of direct messages",
      usual = true
   )]
   member_list:     bool,
   #[option(
      key = "messageHeaders",
      title = "Show in message headers",
      about = "The devices after the name above a message",
      usual = true
   )]
   message_headers: bool,
   #[option(
      key = "profileBadges",
      title = "Show on profiles",
      about = "One badge for each device when you open someone's profile",
      usual = true
   )]
   profile_badges:  bool,
   #[option(
      key = "ignoreBots",
      title = "Ignore bots",
      about = "Bots get no device icons",
      usual = true
   )]
   ignore_bots:     bool,
   #[option(
      key = "showSelf",
      title = "Show my own",
      about = "You also see the devices you are signed in on yourself",
      usual = true
   )]
   show_self:       bool,
}

struct State {
   options:       Options,
   people:        HashMap<u64, Online>,
   bots:          HashSet<u64>,
   drawn:         HashSet<u64>,
   sessions_know: Option<u64>,
   members:       Option<Marker>,
   headers:       Option<Marker>,
   _profiles:     rest::Watch,
   hooks:         Vec<Listener>,
}

impl State {
   fn redraw(&self, user: Option<u64>) {
      for decorator in [&self.members, &self.headers].into_iter().flatten() {
         decorator.refresh(user);
      }
   }

   fn redraw_drawn(&self, user: u64) {
      if self.drawn.contains(&user) || self.drawn.len() >= MOST_PEOPLE {
         self.redraw(Some(user));
      }
   }

   fn make_room(&mut self) {
      if self.people.len() < MOST_PEOPLE {
         return;
      }
      let drawn = &self.drawn;
      self.people.retain(|user, _| drawn.contains(user));
      if self.people.len() >= MOST_PEOPLE {
         self.people.clear();
         self.drawn.clear();
         self.redraw(None);
      }
   }

   fn put(&mut self, user: u64, online: Online) {
      let before = if online.is_nothing() {
         self.people.remove(&user)
      } else {
         self.make_room();
         self.people.insert(user, online)
      };
      if before.unwrap_or_default() != online {
         self.redraw_drawn(user);
      }
   }

   fn note_bot(&mut self, user: u64) {
      if self.bots.insert(user) && self.options.ignore_bots {
         self.redraw_drawn(user);
      }
   }

   fn read_user(&mut self, user: &Tree) -> Option<u64> {
      let id = user.id("id")?;
      if user.truth("bot").unwrap_or(false) {
         self.note_bot(id);
      }
      Some(id)
   }

   fn read_presence(&mut self, presence: &Tree, owner: Option<u64>) {
      let user = presence
         .at("user")
         .and_then(|user| self.read_user(&user))
         .or_else(|| presence.id("user_id"))
         .or(owner);
      let Some(user) = user else {
         return;
      };
      if self.sessions_know == Some(user) {
         return;
      }
      if let Some(online) = Online::from_presence(presence) {
         self.put(user, online);
      }
   }

   fn read_member(&mut self, member: &Tree) {
      let user = member.at("user").and_then(|user| self.read_user(&user));
      if let Some(presence) = member.at("presence") {
         self.read_presence(&presence, user);
      }
   }

   fn read_list(&mut self, list: &Tree) {
      for change in items(list, "ops") {
         let one = change.at("item");
         for item in items(&change, "items").iter().chain(&one) {
            if let Some(member) = item.at("member") {
               self.read_member(&member);
            }
         }
      }
   }

   fn shown(&self, user: u64) -> Option<&Online> {
      if self.options.ignore_bots && self.bots.contains(&user) {
         return None;
      }
      if !self.options.show_self && app::me() == Some(user) {
         return None;
      }
      self.people.get(&user)
   }
}

thread_local! {
   static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn items(json: &Tree, key: &str) -> Vec<Tree> {
   json.field(key).map(|list| list.items()).unwrap_or_default()
}

fn with_state<T>(run: impl FnOnce(&mut State) -> T) -> Option<T> {
   STATE.with_borrow_mut(|state| state.as_mut().map(run))
}

fn beside_names(spot: Hook, decoration: Place) -> Option<Marker> {
   match marks::add(spot, decoration, 0) {
      Ok(decorator) => Some(decorator),
      Err(err) => {
         app::note(&format!(
            "no devices at {} here: {}",
            decoration.name(),
            err.name()
         ));
         None
      },
   }
}

async fn read_bots() {
   let query = "SELECT CAST(json_extract(CAST(v AS TEXT), '$.id') AS TEXT) FROM users WHERE json_extract(CAST(v AS TEXT), '$.bot') = 1";
   match past::ask(query.to_owned(), Vec::new()).await {
      Ok(found) => {
         let bots = found.rows.iter().filter_map(|row| {
            match row.first()? {
               Cell::Text(id) => id.parse::<u64>().ok(),
               Cell::Nothing | Cell::Whole(_) | Cell::Number(_) | Cell::Bytes(_) => None,
            }
         });
         with_state(|state| {
            for bot in bots {
               state.note_bot(bot);
            }
         });
      },
      Err(err) => app::note(&format!("the known bots can't be read yet: {err}")),
   }
}

fn follow(state: &mut State, tag: Hook, event: &Tree) {
   match tag {
      Hook::Presence => state.read_presence(event, None),
      Hook::Presences => {
         for presence in event.items() {
            state.read_presence(&presence, None);
         }
      },
      Hook::Chunk => {
         for member in items(event, "members") {
            state.read_member(&member);
         }
         for presence in items(event, "presences") {
            state.read_presence(&presence, None);
         }
      },
      Hook::SignIn => {
         if let Some(merged) = event.at("merged_presences") {
            let servers = items(&merged, "guilds");
            for presence in items(&merged, "friends")
               .into_iter()
               .chain(servers.iter().flat_map(Tree::items))
            {
               state.read_presence(&presence, None);
            }
         }
         app::later(Hook::ReadBots, 0);
      },
      Hook::List => state.read_list(event),
      Hook::Sessions => {
         if let Some(me) = app::me() {
            state.sessions_know = Some(me);
            state.put(me, Online::from_sessions(&event.items()));
         }
      },
      Hook::Message => {
         if let Some(author) = event.at("author") {
            state.read_user(&author);
         }
      },
      Hook::Members | Hook::Headers | Hook::Profile | Hook::ReadBots => {},
   }
}

struct PlatformIndicators;

#[velacord_sdk::plugin(
   description: "Shows if people are on their PC, phone, browser, console or VR headset, and their status on each of them",
   version: "1.0.7",
   author: "Velacord",
   warning: "Downloads its device icons from velacord.dev, which sees your IP address. No IDs or names are sent",
   enabled: false,
   tags: Hook,
   options: Options,
)]
impl Plugin for PlatformIndicators {
   async fn start() -> Result<(), String> {
      web::needed();
      let profiles = rest::hold_answers(
         Hook::Profile,
         &Route::to(Target::Around((
            "/users/".to_owned(),
            "/profile".to_owned(),
         )))
         .only(Method::Get),
      );
      STATE.set(Some(State {
         options:       Options::load(),
         people:        HashMap::new(),
         bots:          HashSet::new(),
         drawn:         HashSet::new(),
         sessions_know: None,
         members:       beside_names(Hook::Members, Place::MemberName),
         headers:       beside_names(Hook::Headers, Place::AuthorName),
         _profiles:     profiles,
         hooks:         Vec::new(),
      }));
      for (tag, event) in EVENTS {
         let everywhere = Only::ALL;
         match events::listen(tag, event, everywhere) {
            Ok(hook) => {
               with_state(|state| state.hooks.push(hook));
            },
            Err(err) => {
               app::warn(&format!(
                  "{event} can't be read, some devices may be missing: {}",
                  err.name()
               ));
            },
         }
      }
      read_bots().await;
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let event = payload;
      with_state(|state| follow(state, tag, &event));
   }

   async fn later(tag: Hook, _id: u64) {
      if tag == Hook::ReadBots {
         read_bots().await;
      }
   }

   fn draw(tag: Hook, user: u64) -> Option<Drawing> {
      with_state(|state| {
         let wanted = match tag {
            Hook::Members => state.options.member_list,
            Hook::Headers => state.options.message_headers,
            _ => false,
         };
         if !wanted {
            return None;
         }
         if state.drawn.len() < MOST_PEOPLE {
            state.drawn.insert(user);
         }
         let pieces = state.shown(user)?.pieces();
         Some(Drawing { pieces, wash: None })
      })?
   }

   async fn held(_tag: Hook, request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if !(200..300).contains(&status) {
         return None;
      }
      let profile = body.at("")?;
      let badges = with_state(|state| {
         let user = profile
            .at("user")
            .and_then(|user| state.read_user(&user))
            .or(request.user)?;
         if !state.options.profile_badges {
            return None;
         }
         Some(state.shown(user)?.badges())
      })??;
      if badges.is_empty() {
         return None;
      }
      let all = badges
         .into_iter()
         .chain(items(&profile, "badges").iter().map(|it| it.json(false)))
         .collect::<Vec<_>>()
         .join(",");
      profile.change("badges", &format!("[{all}]"));
      None
   }

   async fn changed(_key: OptionsKey, options: Options) {
      with_state(|state| {
         state.options = options;
         state.redraw(None);
      });
   }

   async fn account(_user: u64) {
      with_state(|state| {
         state.sessions_know = None;
         state.redraw(None);
      });
   }
}
