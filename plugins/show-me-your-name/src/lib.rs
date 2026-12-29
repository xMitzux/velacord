mod names;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   screen,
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

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Style {
   #[offer(value = "plain", label = "username")]
   Plain,
   #[offer(value = "at", label = "@username")]
   At,
   #[offer(value = "parens", label = "(username)")]
   Parens,
   #[offer(value = "dot", label = "· username")]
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

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Color {
   #[offer(value = "muted", label = "Muted gray")]
   Muted,
   #[offer(value = "light", label = "Light gray")]
   Light,
   #[offer(value = "blurple", label = "Blurple")]
   Blurple,
   #[offer(value = "custom", label = "Custom")]
   Custom,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "messageHeaders",
      title = "Show in message headers",
      about = "Write the username after the name above a message. Works on Windows and Linux",
      usual = true
   )]
   message_headers: bool,
   #[option(
      key = "memberList",
      title = "Show in the member list",
      about = "Write the username after the names in the member list and in your list of direct messages",
      usual = true
   )]
   member_list:     bool,
   #[option(
      key = "style",
      title = "Style",
      about = "What the username looks like behind the name",
      usual = Style::Plain
   )]
   style:           Style,
   #[option(
      key = "color",
      title = "Color",
      about = "Which color the username has",
      usual = Color::Muted
   )]
   color:           Color,
   #[option(
      key = "customColor",
      title = "Custom color",
      about = "Your own color as a hex code like #f0b232. Pick Custom under Color to use it",
      usual = "#f0b232"
   )]
   custom_color:    String,
   #[option(
      key = "always",
      title = "Show matching usernames",
      about = "Write the username even if the person is already shown with it",
      usual = false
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
   headers:   Option<Marker>,
   members:   Option<Marker>,
   listeners: Vec<Listener>,
}

impl State {
   fn redraw(&self, user: Option<u64>) {
      for decorator in [&self.headers, &self.members].into_iter().flatten() {
         decorator.refresh(user);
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
         app::later(Hook::Load, 0);
      }
   }

   fn missed(&mut self, spot: Spot, user: u64) {
      let tries = self.tries.entry((spot, user)).or_insert(0);
      *tries += 1;
      if *tries <= LOOK_AGAIN_AFTER_MS.len() {
         app::later(Hook::Retry, user);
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
   let place = screen::here();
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
            Place::AuthorName,
         ),
         (
            &mut state.members,
            options.member_list,
            Hook::Members,
            Place::MemberName,
         ),
      ] {
         if !wanted {
            *held = None;
         } else if held.is_none() {
            match marks::add(hook, decoration, 0) {
               Ok(decorator) => *held = Some(decorator),
               Err(err) => {
                  app::note(&format!(
                     "no usernames at {} here: {}",
                     decoration.name(),
                     err.name()
                  ));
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
            app::warn(&format!("names can't be read: {err}"));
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
   app::sleep(*pause).await;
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
      screen::moved(PLACE_CHECK_MS).await;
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
   description: "Writes the real username behind nicknames and display names, so you always know who is who",
   version: "0.2.2",
   author: "Velacord",
   enabled: false,
   tags: Hook,
   options: Options,
)]
impl Plugin for ShowMeYourName {
   async fn start() -> Result<(), String> {
      let options = Options::load();
      place_decorators(&options);
      OPTIONS.set(Some(options));
      let everywhere = Only::ALL;
      let mut listeners = Vec::new();
      for (hook, event) in [
         (Hook::Written, Event::MessageCreate),
         (Hook::MemberChanged, Event::GuildMemberUpdate),
      ] {
         match events::listen(hook, event, everywhere) {
            Ok(listener) => listeners.push(listener),
            Err(err) => app::note(&format!("no {} here: {}", event.name(), err.name())),
         }
      }
      STATE.with_borrow_mut(|state| state.listeners = listeners);
      app::later(Hook::FollowPlace, 0);
      Ok(())
   }

   fn draw(_tag: Hook, user: u64) -> Option<Drawing> {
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
         Some(Drawing {
            pieces: vec![Piece {
               text:    options.style.write(&names.username),
               color:   Some(options.paint()),
               symbols: Vec::new(),
            }],
            wash:   None,
         })
      })
   }

   async fn later(tag: Hook, user: u64) {
      match tag {
         Hook::Load => load_wanted().await,
         Hook::Retry => look_again(user).await,
         Hook::FollowPlace => follow_place().await,
         Hook::Headers | Hook::Members | Hook::Written | Hook::MemberChanged => {},
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      let spot = payload.guild().map_or(Spot::Private, Spot::Server);
      let told = if tag == Hook::Written {
         let member = json.at("member");
         let webhook = json
            .at("webhook_id")
            .is_some_and(|hook| hook.as_id().is_some());
         if webhook || (member.is_none() && spot != Spot::Private) {
            return;
         }
         json
            .at("author")
            .and_then(|author| names::told(&author, member.as_ref()))
      } else {
         json
            .at("user")
            .and_then(|user| names::told(&user, Some(&json)))
      };
      let Some((user, names)) = told else {
         return;
      };
      STATE.with_borrow_mut(|state| state.learn(spot, user, names));
   }

   async fn changed(_key: OptionsKey, options: Options) {
      place_decorators(&options);
      OPTIONS.set(Some(options));
      STATE.with_borrow(|state| state.redraw(None));
   }
}
