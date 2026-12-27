mod names;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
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
      defer,
      sleep,
   },
   log::{
      Level,
      write,
   },
   ui::{
      Decorator,
      Piece,
      Rendered,
      current_place,
      decorate,
      place_moved,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
};

use crate::names::{
   Names,
   Spot,
};

const MOST_NAMES: usize = 20_000;
const LOOK_AGAIN_AFTER_MS: [u32; 3] = [1_000, 4_000, 15_000];
const PLACE_CHECK_MS: u32 = 60_000;

const MUTED: u32 = 0xFF94_9BA4;
const LIGHT: u32 = 0xFFDB_DEE1;
const BLURPLE: u32 = 0xFF58_65F2;
const OPAQUE: u32 = 0xFF00_0000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Style {
   #[choice(value = "plain", label = "username")]
   Plain,
   #[choice(value = "at", label = "@username")]
   At,
   #[choice(value = "parens", label = "(username)")]
   Parens,
   #[choice(value = "dot", label = "· username")]
   Dot,
}

impl Style {
   fn write(self, username: &str) -> String {
      match self {
         Self::Plain => username.to_owned(),
         Self::At => format!("@{username}"),
         Self::Parens => format!("({username})"),
         Self::Dot => format!("· {username}"),
      }
   }
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Color {
   #[choice(value = "muted", label = "Muted gray")]
   Muted,
   #[choice(value = "light", label = "Light gray")]
   Light,
   #[choice(value = "blurple", label = "Blurple")]
   Blurple,
   #[choice(value = "custom", label = "Custom")]
   Custom,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "messageHeaders",
      title = "Show in message headers",
      description = "Write the username after the name above a message. Works on Windows and Linux",
      default = true
   )]
   message_headers: bool,
   #[setting(
      key = "memberList",
      title = "Show in the member list",
      description = "Write the username after the names in the member list and in your list of direct messages",
      default = true
   )]
   member_list:     bool,
   #[setting(
      key = "style",
      title = "Style",
      description = "What the username looks like behind the name",
      default = Style::Plain
   )]
   style:           Style,
   #[setting(
      key = "color",
      title = "Color",
      description = "Which color the username has",
      default = Color::Muted
   )]
   color:           Color,
   #[setting(
      key = "customColor",
      title = "Custom color",
      description = "Your own color as a hex code like #f0b232. Pick Custom under Color to use it",
      default = "#f0b232"
   )]
   custom_color:    String,
   #[setting(
      key = "always",
      title = "Show matching usernames",
      description = "Write the username even if the person is already shown with it",
      default = false
   )]
   always:          bool,
}

impl Options {
   fn paint(&self) -> u32 {
      match self.color {
         Color::Muted => MUTED,
         Color::Light => LIGHT,
         Color::Blurple => BLURPLE,
         Color::Custom => hex_color(&self.custom_color).unwrap_or(MUTED),
      }
   }
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Headers,
   Members,
   Load,
   Retry,
   FollowPlace,
   Written,
   MemberChanged,
}

#[derive(Default)]
struct State {
   names:     HashMap<(Spot, u64), Names>,
   tries:     HashMap<(Spot, u64), usize>,
   wanted:    HashSet<(Spot, u64)>,
   loading:   bool,
   following: bool,
   headers:   Option<Decorator>,
   members:   Option<Decorator>,
   listeners: Vec<Subscription>,
}

impl State {
   fn redraw(&self, user: Option<u64>) {
      for decorator in [&self.headers, &self.members].into_iter().flatten() {
         decorator.invalidate(user);
      }
   }

   fn learn(&mut self, spot: Spot, user: u64, names: Names) {
      if self.names.len() >= MOST_NAMES {
         self.names.clear();
      }
      self.tries.remove(&(spot, user));
      let news = self.names.get(&(spot, user)) != Some(&names);
      if news {
         self.names.insert((spot, user), names);
         self.redraw(Some(user));
      }
   }

   fn want(&mut self, spot: Spot, user: u64) {
      self.wanted.insert((spot, user));
      if !self.loading {
         self.loading = true;
         defer(Hook::Load.into(), 0);
      }
   }

   fn missed(&mut self, spot: Spot, user: u64) {
      let tries = self.tries.entry((spot, user)).or_insert(0);
      *tries += 1;
      if *tries <= LOOK_AGAIN_AFTER_MS.len() {
         defer(Hook::Retry.into(), user);
      }
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
}

fn hex_color(text: &str) -> Option<u32> {
   let digits = text.trim().trim_start_matches('#');
   if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
      return None;
   }
   let full = match digits.len() {
      3 => digits.chars().flat_map(|digit| [digit, digit]).collect(),
      6 => digits.to_owned(),
      _ => return None,
   };
   u32::from_str_radix(&full, 16)
      .ok()
      .map(|color| OPAQUE | color)
}

fn spot() -> Spot {
   let place = current_place();
   match (place.guild, place.channel) {
      (Some(server), _) => Spot::Server(server),
      (None, Some(_)) => Spot::Private,
      (None, None) => Spot::Unknown,
   }
}

fn place_decorators(options: &Options) {
   STATE.with_borrow_mut(|state| {
      for (held, wanted, hook, decoration) in [
         (
            &mut state.headers,
            options.message_headers,
            Hook::Headers,
            Decoration::AuthorName,
         ),
         (
            &mut state.members,
            options.member_list,
            Hook::Members,
            Decoration::MemberName,
         ),
      ] {
         if !wanted {
            *held = None;
         } else if held.is_none() {
            match decorate(hook.into(), decoration.name(), 0) {
               Ok(decorator) => *held = Some(decorator),
               Err(err) => {
                  write(
                     Level::Info,
                     &format!("no usernames at {} here: {}", decoration.name(), err.name()),
                  );
               },
            }
         }
      }
   });
}

async fn load_wanted() {
   loop {
      let wanted = STATE.with_borrow_mut(|state| std::mem::take(&mut state.wanted));
      if wanted.is_empty() {
         STATE.with_borrow_mut(|state| state.loading = false);
         return;
      }
      let mut spots: HashMap<Spot, Vec<u64>> = HashMap::new();
      for (spot, user) in wanted {
         spots.entry(spot).or_default().push(user);
      }
      for (spot, users) in spots {
         let found = names::load(spot, &users).await.unwrap_or_else(|err| {
            write(Level::Warn, &format!("names can't be read: {err}"));
            Vec::new()
         });
         STATE.with_borrow_mut(|state| {
            for (user, names) in found {
               state.learn(spot, user, names);
            }
            for user in users {
               if !state.names.contains_key(&(spot, user)) {
                  state.missed(spot, user);
               }
            }
         });
      }
   }
}

async fn look_again(user: u64) {
   let spot = spot();
   let tries = STATE.with_borrow(|state| state.tries.get(&(spot, user)).copied());
   let Some(pause) = tries.and_then(|tries| LOOK_AGAIN_AFTER_MS.get(tries.checked_sub(1)?)) else {
      return;
   };
   sleep(*pause).await;
   STATE.with_borrow_mut(|state| {
      if !state.names.contains_key(&(spot, user)) {
         state.want(spot, user);
      }
   });
}

async fn follow_place() {
   if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.following, true)) {
      return;
   }
   let mut last = spot();
   loop {
      place_moved(PLACE_CHECK_MS).await;
      let here = spot();
      if here != last {
         last = here;
         STATE.with_borrow_mut(|state| {
            state.tries.clear();
            state.redraw(None);
         });
      }
   }
}

struct ShowMeYourName;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Writes the real username behind nicknames and display names, so you always know who is who",
   version: "0.2.2",
   author: "Velacord",
   enabled: false,
   tags: Hook,
   settings: Options,
)]
impl Plugin for ShowMeYourName {
   async fn init() -> Result<(), String> {
      let options = Options::load();
      place_decorators(&options);
      OPTIONS.set(Some(options));
      let everywhere = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut listeners = Vec::new();
      for (hook, event) in [
         (Hook::Written, Event::MessageCreate),
         (Hook::MemberChanged, Event::GuildMemberUpdate),
      ] {
         match subscribe(hook.into(), event.name(), everywhere) {
            Ok(listener) => listeners.push(listener),
            Err(err) => write(Level::Info, &format!("no {} here: {}", event.name(), err.name())),
         }
      }
      STATE.with_borrow_mut(|state| state.listeners = listeners);
      defer(Hook::FollowPlace.into(), 0);
      Ok(())
   }

   fn render(_tag: Hook, user: u64) -> Option<Rendered> {
      let spot = spot();
      let names = STATE.with_borrow_mut(|state| {
         let names = state.names.get(&(spot, user)).cloned();
         if names.is_none() && !state.tries.contains_key(&(spot, user)) {
            state.want(spot, user);
         }
         names
      })?;
      OPTIONS.with_borrow(|options| {
         let options = options.as_ref()?;
         if names.same() && !options.always {
            return None;
         }
         Some(Rendered {
            pieces: vec![Piece {
               text:  options.style.write(&names.username),
               color: Some(options.paint()),
               icons: Vec::new(),
            }],
            tint:   None,
         })
      })
   }

   async fn deferred(tag: Hook, user: u64) {
      match tag {
         Hook::Load => load_wanted().await,
         Hook::Retry => look_again(user).await,
         Hook::FollowPlace => follow_place().await,
         Hook::Headers | Hook::Members | Hook::Written | Hook::MemberChanged => {},
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      let spot = payload.guild().map_or(Spot::Private, Spot::Server);
      let told = if tag == Hook::Written {
         let member = json.get("member");
         let webhook = json
            .get("webhook_id")
            .is_some_and(|hook| hook.unsigned().is_some());
         if webhook || (member.is_none() && spot != Spot::Private) {
            return;
         }
         json
            .get("author")
            .and_then(|author| names::told(&author, member.as_ref()))
      } else {
         json
            .get("user")
            .and_then(|user| names::told(&user, Some(&json)))
      };
      let Some((user, names)) = told else {
         return;
      };
      STATE.with_borrow_mut(|state| state.learn(spot, user, names));
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      place_decorators(&options);
      OPTIONS.set(Some(options));
      STATE.with_borrow(|state| state.redraw(None));
   }
}
