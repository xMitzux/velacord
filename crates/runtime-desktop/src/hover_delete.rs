use std::{
   collections::HashSet,
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::hover_delete::{
   self,
   HoverDelete,
};

use crate::{
   detour::{
      Original,
      guarded,
   },
   located::{
      self,
      LazyMap,
      OrWarn,
   },
   switches::{
      Flag,
      locked,
   },
   threads,
};

type BarCall = unsafe extern "C" fn(u64, *const *mut u8) -> *mut u8;
type AskCall = unsafe extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> u64;

const MENU_FRESH: Duration = Duration::from_secs(1);
const RECENT_KEPT: usize = 4;

static FOUND: OnceLock<HoverDelete> = OnceLock::new();
static BAR: Original<BarCall> = Original::new();
static ASK: Original<AskCall> = Original::new();
static ON: Flag = Flag::off();
static SEEN: Mutex<Seen> = Mutex::new(Seen {
   trash: Vec::new(),
   menu:  None,
});
static BEING_SENT: LazyLock<Mutex<HashSet<u64>>> = LazyLock::new(Mutex::default);

struct Seen {
   trash: Vec<(u64, Instant)>,
   menu:  Option<(u64, Instant)>,
}

impl Seen {
   fn trash_shown(&mut self, message: u64) {
      self.trash.retain(|&(seen, _)| seen != message);
      if self.trash.len() == RECENT_KEPT {
         self.trash.remove(0);
      }
      self.trash.push((message, Instant::now()));
   }

   fn came_from_trash(&self, message: u64) -> bool {
      let shown = self.trash.iter().find(|&&(seen, _)| seen == message);
      shown.is_some_and(|&(_, shown_at)| {
         self.menu.is_none_or(|(menu, opened)| {
            menu != message || (opened < shown_at && opened.elapsed() > MENU_FRESH)
         })
      })
   }
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("hover_delete::hover_delete", || {
      hover_delete::hover_delete(ix)
   });
   let Some(found) = found.or_warn("hover delete", "") else {
      return;
   };
   FOUND.get_or_init(|| found);
   if unsafe { BAR.at_call(image, found.bar_call, bar, "hover bar") } {
      install_ask(image, ix);
      log::info!("hover delete: hooked the bar @ {:#x}", found.bar_call);
   }
}

fn install_ask(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("hover_delete::delete_ask", || hover_delete::delete_ask(ix));
   if let Some(found) = found.or_warn("hover delete", "the trash button asks first")
      && unsafe { ASK.at_entry(image, found.ask, ask, "delete question") }
   {
      log::info!(
         "hover delete: hooked the delete question @ {:#x}",
         found.ask
      );
   }
}

pub fn enable(on: bool) {
   ON.turn(on);
   if !on {
      locked(&SEEN).trash.clear();
   }
}

pub fn ready() -> bool {
   BAR.is_hooked()
}

pub fn watching() -> bool {
   ON.is_on() && ASK.is_hooked()
}

pub fn menu_opened(message: u64) {
   if message != 0 && ON.is_on() {
      locked(&SEEN).menu = Some((message, Instant::now()));
   }
}

unsafe extern "C" fn bar(kind: u64, parts: *const *mut u8) -> *mut u8 {
   if let Some(found) = FOUND.get().filter(|_| ON.is_on() && !parts.is_null()) {
      let props = unsafe { parts.read() };
      if !props.is_null() {
         guarded(|| unsafe { offer_trash(found, props) });
      }
   }
   unsafe { BAR.function()(kind, parts) }
}

unsafe fn offer_trash(found: &HoverDelete, props: *mut u8) {
   let delete = unsafe { props.add(found.delete) };
   if unsafe { props.add(found.can_delete).read() != 0 && delete.read() == 0 } {
      unsafe { delete.write(1) };
      let message = unsafe { props.add(found.message).cast::<u64>().read_unaligned() };
      locked(&SEEN).trash_shown(message);
   }
}

unsafe extern "C" fn ask(
   pane: u64,
   channel: u64,
   message: u64,
   fourth: u64,
   fifth: u64,
   sixth: u64,
   seventh: u64,
   eighth: u64,
) -> u64 {
   if guarded(|| watching() && locked(&SEEN).came_from_trash(message)) == Some(true) {
      delete_now(channel, message);
      return 0;
   }
   let ask = ASK.function();
   unsafe {
      ask(
         pane, channel, message, fourth, fifth, sixth, seventh, eighth,
      )
   }
}

fn delete_now(channel: u64, message: u64) {
   if !locked(&BEING_SENT).insert(message) {
      return;
   }
   let started = threads::spawn("velacord-quick-delete", move || {
      let deleted = send_delete(channel, message);
      locked(&BEING_SENT).remove(&message);
      if let Some(reason) = deleted.err() {
         log::warn!("hover delete: {reason}");
         phoenix_runtime::toast(&format!("The message is still there: {reason}"));
      }
   });
   if let Err(err) = started {
      locked(&BEING_SENT).remove(&message);
      log::warn!("hover delete: no thread: {err}");
      phoenix_runtime::toast("The message is still there: Velacord could not start the request");
   }
}

fn send_delete(channel: u64, message: u64) -> Result<(), String> {
   let path = format!("/channels/{channel}/messages/{message}");
   let answer = phoenix_runtime::platform()
      .ok_or("Velacord is not ready yet")?
      .discord("DELETE", &path, Vec::new(), Vec::new());
   match answer.map_err(|err| err.to_string())?.status {
      200..300 => Ok(()),
      status => Err(format!("Discord answered with HTTP {status}")),
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_the_trash_button_skips_the_question() {
      let now = Instant::now();
      let ago = |millis| {
         now.checked_sub(Duration::from_millis(millis))
            .expect("a past")
      };
      for (shown, menu, skips) in [
         (Some(5), None, true),
         (None, None, false),
         (Some(5), Some((8, 0)), true),
         (Some(5), Some((7, 300)), false),
         (Some(5), Some((7, 4000)), true),
         (Some(6000), Some((7, 4000)), false),
      ] {
         let seen = Seen {
            trash: shown.map(|at| (7, ago(at))).into_iter().collect(),
            menu:  menu.map(|(message, at)| (message, ago(at))),
         };
         assert_eq!(seen.came_from_trash(7), skips, "{shown:?} {menu:?}");
      }
   }

   #[test]
   fn the_last_four_trash_buttons_are_remembered() {
      let mut seen = Seen {
         trash: Vec::new(),
         menu:  None,
      };
      for message in [1, 2, 3, 4, 2, 5] {
         seen.trash_shown(message);
      }
      let kept: Vec<_> = seen.trash.iter().map(|&(message, _)| message).collect();
      assert_eq!(kept, [3, 4, 2, 5]);
   }
}
