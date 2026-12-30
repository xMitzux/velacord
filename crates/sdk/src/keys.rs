use std::{
   cell::RefCell,
   thread::LocalKey,
};

use crate::{
   Hold,
   Trouble,
   app,
   screen::{
      Keys,
      Shown,
      shortcut,
      toast,
   },
};

const HELD: [&[&str]; 3] = [
   &["ctrl", "control", "commandorcontrol", "cmdorctrl"],
   &["shift"],
   &["alt", "option"],
];

impl Keys {
   #[must_use]
   pub fn parse(text: &str) -> Option<Self> {
      let mut held = [false; HELD.len()];
      let mut rest = Vec::new();
      for word in text.split('+') {
         let word = word.trim().to_ascii_lowercase();
         if let Some(place) = HELD.iter().position(|names| names.contains(&word.as_str())) {
            held[place] = true;
         } else if !word.is_empty() {
            rest.push(word);
         }
      }
      let [key] = rest.try_into().ok()?;
      let [ctrl, shift, alt] = held;
      Some(Self {
         key,
         ctrl,
         shift,
         alt,
      })
   }

   #[must_use]
   pub fn needs_two_hands(&self) -> bool {
      self.ctrl || self.alt
   }

   #[must_use]
   pub fn is_rarely_typed(&self) -> bool {
      let number = self.key.strip_prefix('f').and_then(|n| n.parse().ok());
      self.needs_two_hands() || matches!(number, Some(1_u8..=24))
   }
}

type Place<T> = LocalKey<RefCell<Option<T>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bound {
   Off,
   On,
   Unclear,
   Taken,
}

impl Bound {
   pub fn tell(self, name: &str, keys: &str, hint: &str, announce: bool) {
      let line = match self {
         Self::Off if announce => format!("The {name} is off"),
         Self::On if announce => format!("The {name} is now {}", keys.trim()),
         Self::Off | Self::On => return,
         Self::Unclear => format!("That {name} does not work. {hint}"),
         Self::Taken => format!("Could not set the {name}. Try another key"),
      };
      toast(&line);
   }

   #[must_use]
   pub const fn failed(self) -> bool {
      matches!(self, Self::Unclear | Self::Taken)
   }
}

pub fn bind<T>(
   place: &'static Place<T>,
   text: &str,
   usable: impl FnOnce(&Keys) -> bool,
   take: impl FnOnce(&Keys) -> Result<T, Trouble>,
) -> Bound {
   place.set(None);
   if text.trim().is_empty() {
      return Bound::Off;
   }
   let Some(keys) = Keys::parse(text).filter(usable) else {
      return Bound::Unclear;
   };
   match take(&keys) {
      Ok(held) => {
         place.set(Some(held));
         Bound::On
      },
      Err(why) => {
         app::note(&format!("{} is not free: {}", text.trim(), why.name()));
         Bound::Taken
      },
   }
}

pub fn hold_shortcut(place: &'static Place<Shown>, on: bool, tag: impl Into<u32>, text: &str) {
   if !on {
      place.set(None);
   } else if place.with_borrow(Option::is_none)
      && let Some(keys) = Keys::parse(text)
   {
      place.set(shortcut(tag, &keys).noted(&format!("{text} can't be used")));
   }
}

#[cfg(test)]
mod tests {
   use crate::screen::Keys;

   fn read(text: &str) -> Option<(String, bool, bool, bool)> {
      Keys::parse(text).map(|keys| (keys.key, keys.ctrl, keys.shift, keys.alt))
   }

   #[test]
   fn words_become_keys() {
      assert_eq!(
         read(" Shift + control+ F9"),
         Some(("f9".into(), true, true, false))
      );
      assert_eq!(read("Option+M"), Some(("m".into(), false, false, true)));
      assert_eq!(read("CmdOrCtrl++k"), Some(("k".into(), true, false, false)));
   }

   #[test]
   fn a_shortcut_needs_exactly_one_key() {
      assert_eq!(read("ctrl+alt"), None);
      assert_eq!(read("a+b"), None);
      assert_eq!(read(""), None);
   }

   #[test]
   fn a_bare_letter_is_typed_too_often() {
      let rare = |text| Keys::parse(text).is_some_and(|keys| keys.is_rarely_typed());
      assert!(rare("alt+q") && rare("F24") && rare("shift+f1"));
      assert!(!rare("q") && !rare("shift+q") && !rare("f25") && !rare("f0") && !rare("find"));
   }
}
