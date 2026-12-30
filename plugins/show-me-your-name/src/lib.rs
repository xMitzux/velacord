mod names;

use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   app,
   events,
   events::{
      Event,
      Heard,
   },
   marks,
   marks::{
      Drawing,
      Marker,
      Place,
   },
   screen,
   wording,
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

velacord_sdk::options! {
   message_headers = switch(on),
      "Next to names in the chat",
      "Write the username after the name above a message. Works on Windows and Linux";

   member_list = switch(on),
      "Tags in the member list",
      "Write the username after the names in the member list and in your list of direct messages";

   style = one_of Style {
      *Plain "username",
      At "@username",
      Parens "(username)",
      Dot "· username",
   },
      "Style",
      "What the username looks like behind the name";

   color = one_of Color {
      *Muted "Muted gray",
      Light "Light gray",
      Blurple "Blurple",
      Custom "Custom",
   },
      "Color",
      "Which color the username has";

   custom_color = line("#f0b232"),
      "Custom color",
      "Your own color as a hex code like #f0b232. Pick Custom under Color to use it";

   always = switch(off),
      "Even if both names are the same",
      "Write the username even if the person is already shown with it";
}

impl Options {
   fn paint(&self) -> u32 {
      match self.color {
         Color::Muted => MUTED,
         Color::Light => LIGHT,
         Color::Blurple => BLURPLE,
         Color::Custom => {
            wording::hex_color(&self.custom_color).map_or(MUTED, |color| OPAQUE | color)
         },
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
}

impl State {
   fn redraw(&self, user: Option<u64>) {
      let marks = self.headers.iter().chain(&self.members);
      marks.for_each(|mark| mark.refresh(user));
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

velacord_sdk::memory! {
   STATE: State;
   OPTIONS: Option<Options>;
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

async fn try_once_more(user: u64) {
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
      events::watch([
         (Hook::Written, Event::MessageCreate),
         (Hook::MemberChanged, Event::GuildMemberUpdate),
      ]);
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
         Some(Drawing::words(
            options.style.write(&names.username),
            options.paint(),
         ))
      })
   }

   async fn later(tag: Hook, user: u64) {
      if tag == Hook::Load {
         load_wanted().await;
      } else if tag == Hook::Retry {
         try_once_more(user).await;
      } else {
         follow_place().await;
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
