use std::{
   ffi::c_void,
   sync::Mutex,
};

use crate::{
   enter_to_send::{
      FocusNumber,
      focus_in,
      is_message_box,
   },
   switches::locked,
};

const NOTHING: FocusNumber = [0; 2];

static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Kept {
   window: usize,
   dialog: u64,
   before: FocusNumber,
   seen:   FocusNumber,
}

fn hold(kept: &mut Vec<Kept>, window: usize, dialog: u64, focus: &mut FocusNumber, is_chat: bool) {
   let known = kept.iter_mut().find(|kept| kept.window == window);
   let is_new = known.as_ref().is_none_or(|kept| kept.dialog != dialog);
   let before = known
      .as_ref()
      .map(|kept| kept.before)
      .filter(|_| !is_chat)
      .unwrap_or(*focus);
   if is_new || *focus == before {
      *focus = NOTHING;
   }
   let now = Kept {
      window,
      dialog,
      before,
      seen: *focus,
   };
   match known {
      Some(known) => *known = now,
      None => kept.push(now),
   }
}

fn give_back(kept: &mut Vec<Kept>, window: usize, focus: &mut FocusNumber) {
   let Some(place) = kept.iter().position(|kept| kept.window == window) else {
      return;
   };
   let kept = kept.swap_remove(place);
   if [kept.seen, NOTHING].contains(focus) {
      *focus = kept.before;
   }
}

pub fn goes_to(dialog: Option<u64>, window: *mut c_void) {
   let Some(focus) = focus_in(window) else {
      return;
   };
   let mut kept = locked(&KEPT);
   if dialog.is_none() && kept.is_empty() {
      return;
   }
   let before = unsafe { focus.read_unaligned() };
   let mut now = before;
   match dialog {
      Some(dialog) => {
         let is_chat = is_message_box(now);
         hold(&mut kept, window.addr(), dialog, &mut now, is_chat);
      },
      None => give_back(&mut kept, window.addr(), &mut now),
   }
   if now != before {
      unsafe { focus.write_unaligned(now) };
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const CHAT: FocusNumber = [3, 9];
   const FIELD: FocusNumber = [5, 11];
   const OTHER_CHAT: FocusNumber = [3, 13];

   struct Typing {
      kept:  Vec<Kept>,
      focus: FocusNumber,
   }

   impl Typing {
      const fn in_chat() -> Self {
         Self {
            kept:  Vec::new(),
            focus: CHAT,
         }
      }

      fn drawn(&mut self, dialog: u64) -> FocusNumber {
         let is_chat = [CHAT, OTHER_CHAT].contains(&self.focus);
         hold(&mut self.kept, 1, dialog, &mut self.focus, is_chat);
         self.focus
      }

      fn closed(&mut self) -> FocusNumber {
         give_back(&mut self.kept, 1, &mut self.focus);
         self.focus
      }
   }

   #[test]
   fn the_chat_gets_nothing_while_a_dialog_is_open() {
      let mut typing = Typing::in_chat();
      assert_eq!(typing.drawn(1), NOTHING);
      typing.focus = FIELD;
      assert_eq!(typing.drawn(1), FIELD);
      typing.focus = CHAT;
      assert_eq!(typing.drawn(1), NOTHING);
      assert_eq!((typing.closed(), typing.kept.len()), (CHAT, 0));
   }

   #[test]
   fn the_next_dialog_starts_without_the_field_of_the_last_one() {
      let mut typing = Typing::in_chat();
      typing.drawn(1);
      typing.focus = FIELD;
      assert_eq!(typing.drawn(2), NOTHING);
      typing.focus = FIELD;
      assert_eq!((typing.drawn(2), typing.closed()), (FIELD, CHAT));
   }

   #[test]
   fn a_chat_that_opens_behind_it_is_the_one_to_go_back_to() {
      let mut typing = Typing::in_chat();
      typing.drawn(1);
      typing.focus = OTHER_CHAT;
      assert_eq!((typing.drawn(1), typing.closed()), (NOTHING, OTHER_CHAT));
   }

   #[test]
   fn what_discord_picks_at_the_end_stays() {
      let mut typing = Typing::in_chat();
      typing.drawn(1);
      typing.focus = OTHER_CHAT;
      assert_eq!(typing.closed(), OTHER_CHAT);
      assert_eq!(typing.closed(), OTHER_CHAT);
   }

   #[test]
   fn a_dialog_over_something_else_gives_that_back() {
      let mut typing = Typing::in_chat();
      typing.focus = [8, 1];
      assert_eq!((typing.drawn(1), typing.closed()), (NOTHING, [8, 1]));
   }

   #[test]
   fn another_window_keeps_its_own() {
      let mut typing = Typing::in_chat();
      typing.drawn(1);
      let mut other = OTHER_CHAT;
      hold(&mut typing.kept, 2, 1, &mut other, true);
      typing.focus = FIELD;
      assert_eq!((other, typing.drawn(1)), (NOTHING, FIELD));
      give_back(&mut typing.kept, 2, &mut other);
      assert_eq!((other, typing.closed()), (OTHER_CHAT, CHAT));
   }
}
