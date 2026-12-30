#[cfg(any(target_os = "linux", test))] mod input;
#[cfg(target_os = "linux")] pub mod linux;

use std::sync::{
   Arc,
   Mutex,
   OnceLock,
   mpsc::Sender,
};

use phoenix_runtime::ShortcutPlan;
use phoenix_ui_desktop::Shortcut;

use crate::{
   soon::worker,
   switches::locked,
};

const LETTERS_PER_NAME: usize = 32;

static HELD: Mutex<Vec<(u64, ShortcutPlan)>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modifiers {
   pub alt:   bool,
   pub ctrl:  bool,
   pub shift: bool,
}

impl Modifiers {
   const fn of(shortcut: &ShortcutPlan) -> Self {
      Self {
         ctrl:  shortcut.ctrl,
         shift: shortcut.shift,
         alt:   shortcut.alt,
      }
   }
}

fn seen_by_discord() -> bool {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   return crate::window_keys::ready();
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   false
}

pub fn hold(id: u64, shortcut: ShortcutPlan) {
   if !seen_by_discord() {
      phoenix_ui_desktop::on_shortcut(take_from_system);
   }
   locked(&HELD).push((id, shortcut));
}

pub fn release(id: u64) {
   locked(&HELD).retain(|&(held, _)| held != id);
}

pub fn name_of_key(key: &str) -> Option<Arc<str>> {
   let is_plain = matches!(key.as_bytes(), [key] if key.is_ascii_alphanumeric());
   (is_name(key) && (is_plain || seen_by_discord())).then(|| key.to_ascii_lowercase().into())
}

fn is_name(key: &str) -> bool {
   (1..=LETTERS_PER_NAME).contains(&key.len()) && !key.contains(char::is_control)
}

fn take_from_system(shortcut: Shortcut) -> bool {
   let Shortcut {
      key,
      ctrl,
      shift,
      alt,
   } = shortcut;
   let key = char::from(key).to_string();
   !seen_by_discord() && take(&key, Modifiers { ctrl, shift, alt }, false)
}

pub fn take(key: &str, modifiers: Modifiers, repeats: bool) -> bool {
   let pressed = holders(&locked(&HELD), key, modifiers);
   !pressed.is_empty() && (repeats || tell(pressed))
}

fn holders(held: &[(u64, ShortcutPlan)], key: &str, modifiers: Modifiers) -> Vec<u64> {
   let is_pressed = |shortcut: &ShortcutPlan| {
      shortcut.key.eq_ignore_ascii_case(key) && Modifiers::of(shortcut) == modifiers
   };
   let held = held.iter().filter(|(_, shortcut)| is_pressed(shortcut));
   held.map(|&(id, _)| id).collect()
}

fn tell(pressed: Vec<u64>) -> bool {
   static PRESSES: OnceLock<Option<Sender<Vec<u64>>>> = OnceLock::new();

   let queue = PRESSES.get_or_init(|| {
      worker("velacord-shortcuts", |held: Vec<u64>| {
         for id in held {
            phoenix_runtime::wasm_button_pressed(id);
         }
      })
   });
   queue
      .as_ref()
      .is_some_and(|queue| queue.send(pressed).is_ok())
}

#[cfg(test)]
mod tests {
   use super::*;

   const PLAIN: Modifiers = Modifiers {
      ctrl:  false,
      shift: false,
      alt:   false,
   };
   const CTRL: Modifiers = Modifiers {
      ctrl: true,
      ..PLAIN
   };

   fn shortcut(key: &str, modifiers: Modifiers) -> ShortcutPlan {
      let Modifiers { ctrl, shift, alt } = modifiers;
      ShortcutPlan {
         alt,
         ctrl,
         shift,
         key: key.into(),
      }
   }

   #[test]
   fn a_press_reaches_everyone_who_holds_the_shortcut() {
      let held = [
         (1, shortcut("k", CTRL)),
         (2, shortcut("f8", PLAIN)),
         (3, shortcut("k", CTRL)),
         (
            4,
            shortcut("k", Modifiers {
               shift: true,
               ..CTRL
            }),
         ),
      ];
      assert_eq!(holders(&held, "K", CTRL), [1, 3]);
      assert_eq!(holders(&held, "f8", PLAIN), [2]);
      assert!(holders(&held, "k", PLAIN).is_empty());
      assert!(holders(&held, "j", CTRL).is_empty());
   }

   #[test]
   fn names_of_keys_are_short_and_plain() {
      assert_eq!(name_of_key("K").as_deref(), Some("k"));
      assert_eq!(name_of_key("7").as_deref(), Some("7"));
      let longest = "x".repeat(LETTERS_PER_NAME + 1);
      for name in ["", "\n", "ä", "f8", longest.as_str()] {
         assert_eq!(name_of_key(name), None, "{name:?}");
      }
      assert!(is_name("page up") && is_name("ä") && is_name(&longest[1..]));
      assert!(!is_name("") && !is_name("f\n") && !is_name(&longest));
   }

   #[test]
   fn a_released_shortcut_is_free_again() {
      let ctrl_j = |repeats| take("j", CTRL, repeats);
      assert!(!ctrl_j(true));
      locked(&HELD).push((u64::MAX, shortcut("j", CTRL)));
      assert!(ctrl_j(true));
      release(u64::MAX);
      assert!(!ctrl_j(true));
   }
}
