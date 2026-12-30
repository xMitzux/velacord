use std::collections::BTreeSet;

use velacord_sdk::{
   Hold,
   Spot,
   Tree,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   lists,
   lists::{
      RuleSet,
      Which,
   },
   screen,
   screen::Shown,
   view,
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Voice,
   Shortcut,
}

velacord_sdk::options! {
   servers = servers,
      "Private servers",
      "These servers leave your server list while you stream";

   auto = switch(on),
      "Hide them while you stream",
      "Turn off to hide them only with the shortcut";

   shortcut = switch(on),
      "Hide or show with Ctrl+Alt+H",
      "While you're in Discord";
}

#[derive(Default)]
struct State {
   servers:      BTreeSet<u64>,
   auto:         bool,
   streaming:    bool,
   manual:       bool,
   shown_anyway: bool,
   published:    Vec<u64>,
   rules:        Option<RuleSet>,
}

impl State {
   const fn hidden(&self) -> bool {
      self.manual || (self.auto && self.streaming && !self.shown_anyway)
   }

   fn wanted(&self) -> Vec<u64> {
      if self.hidden() {
         self.servers.iter().copied().collect()
      } else {
         Vec::new()
      }
   }
}

velacord_sdk::memory! {
   KEYS: Option<Shown>;
   STATE: State;
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|c: char| c == ',' || c.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}

fn publish() -> bool {
   STATE.with_borrow_mut(|state| {
      let wanted = state.wanted();
      if wanted == state.published {
         return true;
      }
      let Some(rules) = state.rules.as_ref() else {
         return false;
      };
      match rules.hide(&wanted) {
         Ok(()) => {
            state.published = wanted;
            true
         },
         Err(err) => {
            app::warn(&format!("stream-safe-servers: hiding: {}", err.name()));
            false
         },
      }
   })
}

fn showing_something() -> bool {
   STATE.with_borrow(|state| !state.published.is_empty())
}

fn voice_changed(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   if json.id("user_id") != Some(me) {
      return;
   }
   let streaming = json.id("channel_id").is_some() && json.truth("self_stream") == Some(true);
   let changed = STATE.with_borrow_mut(|state| {
      let changed = state.streaming != streaming;
      state.streaming = streaming;
      if changed {
         state.shown_anyway = false;
      }
      changed
   });
   if !changed {
      return;
   }
   let before = showing_something();
   if !publish() {
      return;
   }
   match (before, showing_something()) {
      (false, true) => screen::toast("Private servers hidden while you stream"),
      (true, false) => screen::toast("Private servers are back"),
      _ => {},
   }
}

fn toggle_by_hand() {
   let (ready, empty) =
      STATE.with_borrow(|state| (state.rules.is_some(), state.servers.is_empty()));
   if !ready {
      screen::toast("This Discord version can't hide servers");
      return;
   }
   if empty {
      screen::toast("Pick your private servers in the plugin settings first");
      return;
   }
   let hide = STATE.with_borrow_mut(|state| {
      if state.hidden() {
         state.manual = false;
         state.shown_anyway = state.streaming;
         false
      } else {
         state.manual = true;
         true
      }
   });
   if !publish() {
      screen::toast("Couldn't change the server list, please try again");
      return;
   }
   screen::toast(if hide {
      "Private servers hidden"
   } else {
      "Private servers are back"
   });
}

struct StreamSafeServers;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Hides the servers you pick from your server list while you go live on Discord. Only the list changes: notifications, search and the quick switcher are not covered",
   version: "1.0.1",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for StreamSafeServers {
   async fn start() -> Result<(), String> {
      let options = Options::load();
      STATE.with_borrow_mut(|state| {
         state.servers = ids_in(&options.servers);
         state.auto = options.auto;
      });
      if !lists::powers(Which::Servers).hide {
         app::note("stream-safe-servers: this Discord build cannot hide servers");
         return Ok(());
      }
      let rules = lists::rules(Which::Servers).map_err(|err| err.name().to_owned())?;
      let all = Only::ALL;
      events::listen(Hook::Voice, Event::VoiceStateUpdate, all)
         .needed("voice events are not available")?;
      STATE.with_borrow_mut(|state| {
         state.rules = Some(rules);
      });
      screen::hold_shortcut(&KEYS, options.shortcut, Hook::Shortcut, "Ctrl+Alt+H");
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::Voice {
         voice_changed(payload);
      }
   }

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      if tag == Hook::Shortcut && matches!(event, view::Touch::Pressed) {
         toggle_by_hand();
      }
   }

   async fn changed(key: OptionsKey, options: Options) {
      match key {
         OptionsKey::Shortcut => {
            screen::hold_shortcut(&KEYS, options.shortcut, Hook::Shortcut, "Ctrl+Alt+H")
         },
         OptionsKey::Servers | OptionsKey::Auto => {
            STATE.with_borrow_mut(|state| {
               state.servers = ids_in(&options.servers);
               state.auto = options.auto;
            });
            publish();
         },
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn hidden_follows_stream_and_hand() {
      let mut state = State {
         auto: true,
         ..State::default()
      };
      assert!(!state.hidden());
      state.streaming = true;
      assert!(state.hidden());
      state.shown_anyway = true;
      assert!(!state.hidden());
      state.manual = true;
      assert!(state.hidden());
      state.auto = false;
      state.manual = false;
      state.shown_anyway = false;
      assert!(!state.hidden());
   }
}
