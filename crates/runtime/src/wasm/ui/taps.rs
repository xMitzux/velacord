use wasmtime::component::Resource;

use super::{
   UiError,
   mounts::{
      Kind,
      Mounted,
   },
   platform,
   refusal,
   ui::{
      self,
      TapModifier,
   },
};
use crate::{
   Gesture,
   Platform,
   TapModifiers,
   UiRefusal,
   wasm::{
      Guest,
      bindings::exports::velacord::plugin::voice_join_handler::Verdict,
      calls::{
         Entry,
         Registry,
         Target,
         lend,
      },
      entities::Lease,
      next_id,
      ui::rows::shown_message,
   },
};

#[derive(Clone, Copy)]
struct Tap {
   single:   bool,
   modifier: Option<TapModifier>,
}

static TAPS: Registry<Tap> = Registry::new();
static VOICE_JOINS: Registry<()> = Registry::new();

type Switch = fn(&dyn Platform, bool) -> Result<(), UiRefusal>;

const TAP_EVENTS: Switch = |platform, on| platform.double_taps(on);
const VOICE_EVENTS: Switch = |platform, on| platform.voice_joins(on);

fn add<T>(registry: &Registry<T>, switch: Switch, target: Target, what: T) -> Result<u64, UiError> {
   let platform = platform()?;
   let mut entries = registry.entries();
   if entries.is_empty() {
      switch(platform, true).map_err(refusal)?;
   }
   let id = next_id();
   entries.push(Entry { id, target, what });
   Ok(id)
}

fn take_away<T>(registry: &Registry<T>, switch: Switch, id: u64) {
   let mut entries = registry.entries();
   entries.retain(|entry| entry.id != id);
   if entries.is_empty()
      && let Some(platform) = crate::platform()
      && let Err(refused) = switch(platform, false)
   {
      log::debug!("could not switch off taps or voice requests: {refused:?}");
   }
}

pub(super) fn remove(id: u64) {
   take_away(&TAPS, TAP_EVENTS, id);
}

pub(super) fn remove_voice(id: u64) {
   take_away(&VOICE_JOINS, VOICE_EVENTS, id);
}

impl Guest {
   pub(super) fn hook_taps(
      &mut self,
      tag: u32,
      single: bool,
      modifier: Option<TapModifier>,
   ) -> Result<Resource<Mounted>, UiError> {
      let id = add(&TAPS, TAP_EVENTS, self.target(tag), Tap {
         single,
         modifier,
      })?;
      self.mounted(Kind::Tap, id)
   }

   pub(super) fn hook_voice_joins(&mut self, tag: u32) -> Result<Resource<Mounted>, UiError> {
      if !self.answers(|exports| exports.voice.is_some()) {
         return Err(UiError::Invalid);
      }
      let id = add(&VOICE_JOINS, VOICE_EVENTS, self.target(tag), ())?;
      self.mounted(Kind::VoiceJoin, id)
   }
}

fn tapped(target: &Target, message: &Lease) -> Option<ui::Gesture> {
   let (session, tag) = target.reach()?;
   let gesture = session.blocking(async |accessor, exports| {
      match &exports.ui {
         Some(handler) => {
            let call = |message| handler.call_double_tapped(accessor, tag, message);
            lend(accessor, message.root(), call).await
         },
         None => Ok(None),
      }
   });
   gesture.flatten()
}

#[must_use]
pub fn single_taps() -> bool {
   TAPS.has(|tap| tap.single)
}

pub fn single_tapped(message: &str) -> bool {
   let targets = TAPS.targets(|tap| tap.single);
   if targets.is_empty() {
      return false;
   }
   let message = shown_message(message);
   for target in &targets {
      tapped(target, &message);
   }
   message.end();
   true
}

fn held(wanted: Option<TapModifier>, held: Option<TapModifiers>) -> bool {
   held.is_none_or(|held| {
      match wanted {
         Some(TapModifier::Ctrl) => held.ctrl,
         Some(TapModifier::Shift) => held.shift,
         None => true,
      }
   })
}

#[must_use]
pub fn double_tapped(message: &str, modifiers: Option<TapModifiers>) -> Option<Gesture> {
   let targets = TAPS.targets(|tap| !tap.single && held(tap.modifier, modifiers));
   let message = shown_message(message);
   let gesture = targets.iter().find_map(|target| tapped(target, &message));
   message.end();
   gesture.map(|gesture| {
      match gesture {
         ui::Gesture::Edit => Gesture::Edit,
         ui::Gesture::Reply => Gesture::Reply,
      }
   })
}

#[must_use]
pub fn voice_join(channel: u64) -> bool {
   VOICE_JOINS
      .targets(|()| true)
      .iter()
      .filter_map(Target::reach)
      .all(|(session, tag)| {
         let verdict = session.blocking(async |accessor, exports| {
            match &exports.voice {
               Some(handler) => {
                  handler
                     .call_on_voice_join_request(accessor, tag, channel)
                     .await
               },
               None => Ok(Verdict::Keep),
            }
         });
         verdict != Some(Verdict::Drop)
      })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_wanted_key_has_to_be_held_when_the_keys_are_known() {
      let keys = |ctrl, shift| Some(TapModifiers { ctrl, shift });
      assert!(held(None, keys(false, false)) && held(None, None));
      assert!(held(Some(TapModifier::Ctrl), keys(true, false)));
      assert!(!held(Some(TapModifier::Ctrl), keys(false, true)));
      assert!(!held(Some(TapModifier::Shift), keys(true, false)));
      assert!(held(Some(TapModifier::Shift), None));
   }
}
