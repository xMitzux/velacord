mod devices;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      running_on,
   },
   http::require_grant,
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   types::Platform,
   ui::{
      Decorator,
      Rendered,
      decorate,
   },
};
use velacord_sdk::Decoration;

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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "memberList",
      title = "Show in the member list",
      description = "The devices after a name in the member list and in your list of direct messages",
      default = true
   )]
   member_list:     bool,
   #[setting(
      key = "messageHeaders",
      title = "Show in message headers",
      description = "The devices after the name above a message",
      default = true
   )]
   message_headers: bool,
   #[setting(
      key = "profileBadges",
      title = "Show on profiles",
      description = "One badge for each device when you open someone's profile",
      default = true
   )]
   profile_badges:  bool,
   #[setting(
      key = "ignoreBots",
      title = "Ignore bots",
      description = "Bots get no device icons",
      default = true
   )]
   ignore_bots:     bool,
   #[setting(
      key = "showSelf",
      title = "Show my own",
      description = "You also see the devices you are signed in on yourself",
      default = true
   )]
   show_self:       bool,
}

struct State {
   options:       Options,
   pixels:        bool,
   people:        HashMap<u64, Online>,
   bots:          HashSet<u64>,
   drawn:         HashSet<u64>,
   sessions_know: Option<u64>,
   members:       Option<Decorator>,
   headers:       Option<Decorator>,
   _profiles:     Interceptor,
   hooks:         Vec<Subscription>,
}

impl State {
   fn redraw(&self, user: Option<u64>) {
      for decorator in [&self.members, &self.headers].into_iter().flatten() {
         decorator.invalidate(user);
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

   fn read_user(&mut self, user: &Value) -> Option<u64> {
      let id = user.get("id")?.unsigned()?;
      if user.get("bot").and_then(|bot| bot.boolean()).unwrap_or(false) {
         self.note_bot(id);
      }
      Some(id)
   }

   fn read_presence(&mut self, presence: &Value, owner: Option<u64>) {
      let user = presence
         .get("user")
         .and_then(|user| self.read_user(&user))
         .or_else(|| presence.get("user_id")?.unsigned())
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

   fn read_member(&mut self, member: &Value) {
      let user = member.get("user").and_then(|user| self.read_user(&user));
      if let Some(presence) = member.get("presence") {
         self.read_presence(&presence, user);
      }
   }

   fn read_list(&mut self, list: &Value) {
      for change in items(list, "ops") {
         let one = change.get("item");
         for item in items(&change, "items").iter().chain(&one) {
            if let Some(member) = item.get("member") {
               self.read_member(&member);
            }
         }
      }
   }

   fn shown(&self, user: u64) -> Option<&Online> {
      if self.options.ignore_bots && self.bots.contains(&user) {
         return None;
      }
      if !self.options.show_self && current_user() == Some(user) {
         return None;
      }
      self.people.get(&user)
   }
}

thread_local! {
   static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn items(json: &Value, key: &str) -> Vec<Value> {
   json.get(key).map(|list| list.items()).unwrap_or_default()
}

fn with_state<T>(run: impl FnOnce(&mut State) -> T) -> Option<T> {
   STATE.with_borrow_mut(|state| state.as_mut().map(run))
}

fn beside_names(spot: Hook, decoration: Decoration) -> Option<Decorator> {
   match decorate(spot.into(), decoration.name(), 0) {
      Ok(decorator) => Some(decorator),
      Err(err) => {
         write(
            Level::Info,
            &format!("no devices at {} here: {}", decoration.name(), err.name()),
         );
         None
      },
   }
}

async fn read_bots() {
   let query = "SELECT CAST(json_extract(CAST(v AS TEXT), '$.id') AS TEXT) FROM users \
                WHERE json_extract(CAST(v AS TEXT), '$.bot') = 1";
   match sql(query.to_owned(), Vec::new()).await {
      Ok(found) => {
         let bots = found.rows.iter().filter_map(|row| {
            match row.first()? {
               Cell::Text(id) => id.parse::<u64>().ok(),
               Cell::Null | Cell::Integer(_) | Cell::Real(_) | Cell::Blob(_) => None,
            }
         });
         with_state(|state| {
            for bot in bots {
               state.note_bot(bot);
            }
         });
      },
      Err(err) => write(Level::Info, &format!("the known bots can't be read yet: {err}")),
   }
}

fn follow(state: &mut State, tag: Hook, event: &Value) {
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
         if let Some(merged) = event.get("merged_presences") {
            let servers = items(&merged, "guilds");
            for presence in items(&merged, "friends")
               .into_iter()
               .chain(servers.iter().flat_map(Value::items))
            {
               state.read_presence(&presence, None);
            }
         }
         defer(Hook::ReadBots.into(), 0);
      },
      Hook::List => state.read_list(event),
      Hook::Sessions => {
         if let Some(me) = current_user() {
            state.sessions_know = Some(me);
            state.put(me, Online::from_sessions(&event.items()));
         }
      },
      Hook::Message => {
         if let Some(author) = event.get("author") {
            state.read_user(&author);
         }
      },
      Hook::Members | Hook::Headers | Hook::Profile | Hook::ReadBots => {},
   }
}

struct PlatformIndicators;

#[velacord_sdk::plugin(
   grants: [gateway, discord_write, http],
   description: "Shows if people are on their PC, phone, browser, console or VR headset, and their status on each of them",
   version: "1.0.6",
   author: "Velacord",
   warning: "Downloads its device icons from velacord.dev, which sees your IP address. No IDs or names are sent",
   enabled: false,
   tags: Hook,
   settings: Options,
)]
impl Plugin for PlatformIndicators {
   async fn init() -> Result<(), String> {
      require_grant();
      let profiles = intercept_responses(Hook::Profile.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Endpoint::Path(Pattern {
            prefix: "/users/".to_owned(),
            suffix: Some("/profile".to_owned()),
         }),
      });
      STATE.set(Some(State {
         options:       Options::load(),
         pixels:        matches!(running_on(), Platform::Android | Platform::Ios),
         people:        HashMap::new(),
         bots:          HashSet::new(),
         drawn:         HashSet::new(),
         sessions_know: None,
         members:       beside_names(Hook::Members, Decoration::MemberName),
         headers:       beside_names(Hook::Headers, Decoration::AuthorName),
         _profiles:     profiles,
         hooks:         Vec::new(),
      }));
      for (tag, event) in EVENTS {
         let everywhere = Filter {
            channel: None,
            guild:   None,
            author:  None,
         };
         match subscribe(tag.into(), event, everywhere) {
            Ok(hook) => {
               with_state(|state| state.hooks.push(hook));
            },
            Err(err) => {
               write(
                  Level::Warn,
                  &format!("{event} can't be read, some devices may be missing: {}", err.name()),
               );
            },
         }
      }
      read_bots().await;
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let event = payload.json();
      with_state(|state| follow(state, tag, &event));
   }

   async fn deferred(tag: Hook, _id: u64) {
      if tag == Hook::ReadBots {
         read_bots().await;
      }
   }

   fn render(tag: Hook, user: u64) -> Option<Rendered> {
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
         let pieces = state.shown(user)?.pieces(state.pixels);
         Some(Rendered { pieces, tint: None })
      })?
   }

   async fn discord_rewrite_response(
      _tag: Hook,
      request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if !(200..300).contains(&status) {
         return None;
      }
      let profile = body.json()?;
      let badges = with_state(|state| {
         let user = profile
            .get("user")
            .and_then(|user| state.read_user(&user))
            .or(request.user)?;
         if !state.options.profile_badges {
            return None;
         }
         Some(state.shown(user)?.badges(state.pixels))
      })??;
      if badges.is_empty() {
         return None;
      }
      let all = badges
         .into_iter()
         .chain(items(&profile, "badges").iter().map(Value::to_text))
         .collect::<Vec<_>>()
         .join(",");
      profile.set("badges", &format!("[{all}]")).then(|| Response {
         status,
         body: profile.to_text(),
      })
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      with_state(|state| {
         state.options = options;
         state.redraw(None);
      });
   }

   async fn account_switched(_user: u64) {
      with_state(|state| {
         state.sessions_know = None;
         state.redraw(None);
      });
   }
}
