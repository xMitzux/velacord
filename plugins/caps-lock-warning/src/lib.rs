use std::cell::{
   Cell as Counter,
   RefCell,
};

use velacord_sdk::{
   Spot,
   Trouble,
   Verdict,
   app,
   screen,
   sound::{
      self,
      Clip,
   },
   tone::{
      Note,
      melody,
   },
   typing::{
      self,
      Moment,
      Stroke,
   },
};

const BEEP: u32 = 1;
const CAPS_IN_A_ROW: u32 = 3;
const QUIET_MS: u64 = 60_000;

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "beep",
      title = "Also play a short beep",
      about = "A soft beep along with the message",
      usual = false
   )]
   beep: bool,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
   static IN_A_ROW: Counter<u32> = const { Counter::new(0) };
   static WARNED_AT: Counter<u64> = const { Counter::new(0) };
   static SOUND_FAILED: Counter<bool> = const { Counter::new(false) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

#[derive(Debug, PartialEq, Eq)]
enum Letter {
   CapsLocked,
   Normal,
   Other,
}

fn letter_kind(key: &Stroke) -> Letter {
   if key.ctrl || key.alt {
      return Letter::Other;
   }
   let Some(text) = key.text.as_deref() else {
      return Letter::Other;
   };
   let mut letters = text.chars();
   let (Some(letter), None) = (letters.next(), letters.next()) else {
      return Letter::Other;
   };
   if !letter.is_alphabetic() || letter.is_uppercase() == letter.is_lowercase() {
      return Letter::Other;
   }
   if letter.is_uppercase() != key.shift {
      Letter::CapsLocked
   } else {
      Letter::Normal
   }
}

fn beep_sound() -> Vec<u8> {
   melody(
      &[Note::new(880.0, 70), Note::rest(40), Note::new(660.0, 90)],
      0.5,
   )
}

struct CapsLockWarning;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Tells you when you are typing with Caps Lock on, before you send a shouting message",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CapsLockWarning {
   async fn start() -> Result<(), String> {
      match typing::follow(0u32, Moment::Key) {
         Ok(hook) => HOOK.set(Some(hook)),
         Err(err) => {
            app::note(&format!(
               "caps-lock-warning: no key hook in this build: {}",
               err.name()
            ))
         },
      }
      Ok(())
   }

   fn before_key(_tag: u32, key: Stroke, _place: Spot) -> Verdict {
      match letter_kind(&key) {
         Letter::CapsLocked => {
            let count = IN_A_ROW.get() + 1;
            IN_A_ROW.set(count);
            let at = app::clock();
            if count >= CAPS_IN_A_ROW && at.saturating_sub(WARNED_AT.get()) >= QUIET_MS {
               WARNED_AT.set(at);
               screen::toast("Caps Lock is on");
               if options().beep {
                  app::later(BEEP, 0);
               }
            }
         },
         Letter::Normal => {
            IN_A_ROW.set(0);
            WARNED_AT.set(0);
         },
         Letter::Other => {},
      }
      Verdict::Keep
   }

   async fn later(tag: u32, _id: u64) {
      if tag != BEEP {
         return;
      }
      match sound::play(Clip::Bytes(beep_sound()), 50).await {
         Ok(()) | Err(Trouble::Busy) => {},
         Err(err) => {
            app::warn(&format!("caps-lock-warning: play: {}", err.name()));
            if !SOUND_FAILED.replace(true) {
               screen::toast("Caps Lock Warning can't play sounds on this computer");
            }
         },
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn stroke(text: &str, shift: bool) -> Stroke {
      Stroke {
         key: text.to_lowercase(),
         text: Some(text.to_owned()),
         ctrl: false,
         shift,
         alt: false,
      }
   }

   #[test]
   fn tells_caps_lock_from_shift() {
      assert_eq!(letter_kind(&stroke("A", false)), Letter::CapsLocked);
      assert_eq!(letter_kind(&stroke("a", true)), Letter::CapsLocked);
      assert_eq!(letter_kind(&stroke("A", true)), Letter::Normal);
      assert_eq!(letter_kind(&stroke("a", false)), Letter::Normal);
      assert_eq!(letter_kind(&stroke("1", false)), Letter::Other);
   }
}
