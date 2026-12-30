use wasmtime::component::Resource;

use super::{
   lenses,
   rows::shown_message,
};
use crate::{
   Denied,
   Gesture,
   Platform,
   TapKeys,
   wasm::{
      Guest,
      bindings::velacord::api::chat::{
         self,
         Completion,
         Host,
         HostWatch,
         Lens,
         Tap,
      },
      calls::{
         Entry,
         Registry,
         Target,
         pass_along,
      },
      data::Lease,
      next_id,
      trouble::{
         Trouble,
         platform,
      },
   },
};

static TAPS: Registry<Tap> = Registry::new();
static JOINS: Registry<()> = Registry::new();

type Switch = fn(&dyn Platform, bool) -> Result<(), Denied>;

const TAP_EVENTS: Switch = |platform, on| platform.watch_double_taps(on);
const JOIN_EVENTS: Switch = |platform, on| platform.watch_voice_entry(on);

fn add<T>(registry: &Registry<T>, switch: Switch, target: Target, what: T) -> Result<u64, Trouble> {
   let platform = platform()?;
   let mut entries = registry.entries();
   if entries.is_empty() {
      switch(platform, true)?;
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

#[derive(Clone, Copy)]
enum Watched {
   Taps,
   Joins,
   Completions,
}

pub struct Watch {
   what: Watched,
   id:   u64,
}

impl Drop for Watch {
   fn drop(&mut self) {
      match self.what {
         Watched::Taps => take_away(&TAPS, TAP_EVENTS, self.id),
         Watched::Joins => take_away(&JOINS, JOIN_EVENTS, self.id),
         Watched::Completions => {
            if let Some(platform) = crate::platform() {
               platform.hints_removed(self.id);
            }
         },
      }
   }
}

impl Host for Guest {
   fn watch_taps(&mut self, tag: u32, tap: Tap) -> Result<Resource<Watch>, Trouble> {
      let id = add(&TAPS, TAP_EVENTS, self.target(tag), tap)?;
      self.keep(Watch {
         what: Watched::Taps,
         id,
      })
   }

   fn watch_joins(&mut self, tag: u32) -> Result<Resource<Watch>, Trouble> {
      if !self.answers(|exports| exports.join.is_some()) {
         return Err(Trouble::Invalid);
      }
      let id = add(&JOINS, JOIN_EVENTS, self.target(tag), ())?;
      self.keep(Watch {
         what: Watched::Joins,
         id,
      })
   }

   fn complete(&mut self, rows: Vec<Completion>) -> Result<Resource<Watch>, Trouble> {
      let id = self.offer_completions(rows)?;
      self.keep(Watch {
         what: Watched::Completions,
         id,
      })
   }

   fn blur(&mut self, message: u64, on: bool) {
      if let Some(platform) = crate::platform() {
         platform.set_blurred(message, on);
      }
   }

   fn pick_areas(&mut self, on: bool) -> bool {
      crate::platform().is_some_and(|platform| platform.set_picker(on))
   }

   fn show_areas(&mut self, on: bool) {
      if let Some(platform) = crate::platform() {
         platform.show_picked_areas(on);
      }
   }

   fn forget_areas(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.clear_picked_areas();
      }
   }

   fn set_lens(&mut self, lens: Option<Lens>) -> bool {
      lenses::zoom(&self.plugin.name, lens.as_ref())
   }

   fn lens_now(&mut self) -> Option<Lens> {
      lenses::current_zoom()
   }

   fn louder(&mut self, factor: f32) -> bool {
      lenses::louder(&self.plugin.name, factor)
   }
}

impl HostWatch for Guest {
   fn drop(&mut self, watch: Resource<Watch>) -> wasmtime::Result<()> {
      self.release(watch)
   }
}

fn tapped(target: &Target, message: &Lease) -> Option<chat::Gesture> {
   let (session, tag) = target.reach()?;
   let gesture = session.blocking(async |accessor, exports| {
      match &exports.tap {
         Some(handler) => {
            let tree = pass_along(accessor, message.root())?;
            handler.call_tapped(accessor, tag, tree).await
         },
         None => Ok(None),
      }
   });
   gesture.flatten()
}

#[must_use]
pub fn single_taps() -> bool {
   TAPS.has(|tap| *tap == Tap::One)
}

pub fn single_tapped(message: &str) -> bool {
   let targets = TAPS.targets(|tap| *tap == Tap::One);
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

fn twice(wanted: Tap, held: Option<TapKeys>) -> bool {
   match wanted {
      Tap::One => false,
      Tap::Two => true,
      Tap::TwoWithCtrl => held.is_none_or(|held| held.ctrl),
      Tap::TwoWithShift => held.is_none_or(|held| held.shift),
   }
}

#[must_use]
pub fn gesture_of_two_taps(message: &str, modifiers: Option<TapKeys>) -> Option<Gesture> {
   let targets = TAPS.targets(|tap| twice(*tap, modifiers));
   let message = shown_message(message);
   let gesture = targets.iter().find_map(|target| tapped(target, &message));
   message.end();
   gesture.map(|gesture| {
      match gesture {
         chat::Gesture::Edit => Gesture::Edit,
         chat::Gesture::Reply => Gesture::Reply,
      }
   })
}

#[must_use]
pub fn join_calls(channel: u64) -> bool {
   JOINS
      .targets(|()| true)
      .iter()
      .filter_map(Target::reach)
      .all(|(session, tag)| {
         let may_join = session.blocking(async |accessor, exports| {
            match &exports.join {
               Some(handler) => handler.call_may_join(accessor, tag, channel).await,
               None => Ok(true),
            }
         });
         may_join != Some(false)
      })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_wanted_key_has_to_be_held_when_the_keys_are_known() {
      let keys = |ctrl, shift| Some(TapKeys { ctrl, shift });
      assert!(twice(Tap::Two, keys(false, false)) && twice(Tap::Two, None));
      assert!(twice(Tap::TwoWithCtrl, keys(true, false)));
      assert!(!twice(Tap::TwoWithCtrl, keys(false, true)));
      assert!(!twice(Tap::TwoWithShift, keys(true, false)));
      assert!(twice(Tap::TwoWithShift, None));
      assert!(!twice(Tap::One, None) && !twice(Tap::One, keys(true, true)));
   }
}
