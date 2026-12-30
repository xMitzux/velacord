use std::{
   sync::Arc,
   time::Instant,
};

use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::api::{
      base::{
         Spot,
         Verdict,
      },
      typing::{
         Host,
         HostWatch,
         Input,
         Moment,
         Stroke,
      },
   },
   calls::{
      Entry,
      Registry,
      Target,
   },
   next_id,
   places,
   session::Session,
   trouble::{
      Trouble,
      platform,
   },
};
use crate::{
   Picker,
   delays::{
      self,
      Step,
   },
   permissions::Links,
};

pub const MOST_PASTE_BYTES: usize = 1 << 20;

static WATCHES: [Registry<()>; 5] = [const { Registry::new() }; 5];

const fn watches(moment: Moment) -> &'static Registry<()> {
   &WATCHES[moment as usize]
}

fn watching(moment: Moment) -> Vec<Target> {
   watches(moment).targets(|()| true)
}

fn pickers(picker: Picker, on: bool) {
   if let Some(platform) = crate::platform() {
      platform.pickers(picker, on);
   }
}

fn switch(moment: Moment, on: bool) -> Result<(), Trouble> {
   match moment {
      Moment::Send => {},
      Moment::Key => platform()?.composer_keys(on)?,
      Moment::Paste => platform()?.composer_pastes(on)?,
      Moment::Emoji => pickers(Picker::Emoji, on),
      Moment::Sticker => pickers(Picker::Sticker, on),
   }
   Ok(())
}

pub struct Watch {
   id:     u64,
   moment: Moment,
}

impl Drop for Watch {
   fn drop(&mut self) {
      let mut watches = watches(self.moment).entries();
      watches.retain(|watch| watch.id != self.id);
      if watches.is_empty()
         && let Err(err) = switch(self.moment, false)
      {
         log::debug!("wasm: {:?} stays watched: {err:?}", self.moment);
      }
   }
}

impl Host for Guest {
   fn follow(&mut self, tag: u32, moment: Moment) -> Result<Resource<Watch>, Trouble> {
      let id = next_id();
      let target = self.target(tag);
      let mut watches = watches(moment).entries();
      if watches.is_empty() {
         switch(moment, true)?;
      }
      watches.push(Entry {
         id,
         target,
         what: (),
      });
      drop(watches);
      self.keep(Watch { id, moment })
   }
}

impl HostWatch for Guest {
   fn drop(&mut self, watch: Resource<Watch>) -> wasmtime::Result<()> {
      self.release(watch)
   }
}

#[track_caller]
fn ask(session: &Arc<Session>, tag: u32, input: Input, spot: Spot) -> Option<Verdict> {
   session.blocking(async |accessor, exports| {
      match &exports.typing {
         Some(handler) => handler.call_before(accessor, tag, input, spot).await,
         None => Ok(Verdict::Keep),
      }
   })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
   pub key:   String,
   pub text:  Option<String>,
   pub ctrl:  bool,
   pub shift: bool,
   pub alt:   bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Paste {
   Keep,
   Drop,
   Replace(String),
}

#[must_use]
pub fn key(pressed: &Key) -> bool {
   let targets = watching(Moment::Key);
   if targets.is_empty() {
      return true;
   }
   let spot = places::here();
   targets
      .iter()
      .filter_map(Target::reach)
      .all(|(session, tag)| {
         let stroke = Stroke {
            key:   pressed.key.clone(),
            text:  pressed.text.clone(),
            ctrl:  pressed.ctrl,
            alt:   pressed.alt,
            shift: pressed.shift,
         };
         !matches!(
            ask(&session, tag, Input::Key(stroke), spot),
            Some(Verdict::Drop)
         )
      })
}

#[must_use]
pub fn paste(text: &str) -> Paste {
   if text.len() > MOST_PASTE_BYTES {
      return Paste::Keep;
   }
   let targets = watching(Moment::Paste);
   if targets.is_empty() {
      return Paste::Keep;
   }
   let spot = places::here();
   let mut changed = None;
   for (session, tag) in targets.iter().filter_map(Target::reach) {
      let offered = changed.as_deref().unwrap_or(text).to_owned();
      match ask(&session, tag, Input::Paste(offered), spot) {
         Some(Verdict::Drop) => return Paste::Drop,
         Some(Verdict::Swap(new)) if new.len() <= MOST_PASTE_BYTES => changed = Some(new),
         Some(Verdict::Swap(_) | Verdict::Keep) | None => {},
      }
   }
   changed.map_or(Paste::Keep, Paste::Replace)
}

#[must_use]
pub fn emoji(emoji: u64, channel: Option<u64>) -> Option<String> {
   let targets = watching(Moment::Emoji);
   if targets.is_empty() {
      return None;
   }
   let spot = places::of(channel);
   targets
      .iter()
      .filter_map(Target::reach)
      .find_map(|(session, tag)| {
         match ask(&session, tag, Input::Emoji(emoji), spot) {
            Some(Verdict::Swap(instead)) => Some(instead),
            Some(Verdict::Drop | Verdict::Keep) | None => None,
         }
      })
}

#[must_use]
pub fn sticker(sticker: u64, channel: Option<u64>) -> bool {
   let targets = watching(Moment::Sticker);
   if targets.is_empty() {
      return false;
   }
   let spot = places::of(channel);
   targets
      .iter()
      .filter_map(Target::reach)
      .any(|(session, tag)| {
         matches!(
            ask(&session, tag, Input::Sticker(sticker), spot),
            Some(Verdict::Drop)
         )
      })
}

#[must_use]
pub fn looks_into_sends() -> bool {
   watches(Moment::Send).has(|()| true)
}

#[must_use]
pub fn before_sending(mut text: String, channel: Option<&str>) -> Option<String> {
   let targets = watching(Moment::Send);
   if targets.is_empty() {
      return Some(text);
   }
   let spot = places::of(channel.and_then(|channel| channel.parse().ok()));
   for (session, tag) in targets.iter().filter_map(Target::reach) {
      let plugin = &session.shared;
      let started = Instant::now();
      let verdict = ask(&session, tag, Input::Send(text.clone()), spot);
      delays::note(Step::Sending, &plugin.name, started.elapsed());
      let new = match verdict {
         Some(Verdict::Drop) => return None,
         Some(Verdict::Swap(new)) => new,
         Some(Verdict::Keep) | None => continue,
      };
      let stranger = plugin
         .permissions
         .added(&Links::scan(&text), &Links::scan(&new), |_| false);
      if let Some(host) = stranger {
         log::warn!(
            "[{}] a message was changed to add {host:?}, that change is left out",
            plugin.name
         );
      } else {
         text = new;
      }
   }
   Some(text)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn every_moment_has_its_own_list() {
      let moments = [
         Moment::Send,
         Moment::Key,
         Moment::Paste,
         Moment::Emoji,
         Moment::Sticker,
      ];
      assert_eq!(moments.len(), WATCHES.len());
      for (at, moment) in moments.into_iter().enumerate() {
         assert!(std::ptr::eq(watches(moment), &WATCHES[at]));
      }
   }

   #[test]
   fn without_a_plugin_everything_goes_its_usual_way() {
      let stroke = Key {
         key:   "a".to_owned(),
         text:  None,
         ctrl:  false,
         shift: false,
         alt:   false,
      };
      assert!(key(&stroke));
      assert_eq!(paste("text"), Paste::Keep);
      assert_eq!(emoji(1, None), None);
      assert!(!sticker(1, None));
      assert_eq!(
         before_sending("text".to_owned(), None).as_deref(),
         Some("text")
      );
   }
}
