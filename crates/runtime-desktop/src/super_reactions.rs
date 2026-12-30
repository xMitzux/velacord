use std::{
   cell::Cell,
   ffi::c_void,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::reactions::{
   self,
   ReactionCheck,
};

use crate::{
   detour::Original,
   located::{
      self,
      LazyMap,
   },
   switches::Flag,
};

type PollCall = unsafe extern "C" fn(*mut u8, *mut u8, *mut c_void);
type ClickCall = unsafe extern "C" fn(usize, u64, u64, usize, usize, usize, usize, usize);
type ReactedCall = unsafe extern "C" fn(*const c_void, *const Asked, usize) -> bool;

#[repr(C)]
struct Asked {
   channel:  *const u64,
   message:  *const u64,
   emoji:    *const c_void,
   as_super: *mut u8,
}

struct Clicks(Mutex<Vec<([u64; 2], Instant)>>);

impl Clicks {
   const REMEMBERED: Duration = Duration::from_secs(60);

   const fn none() -> Self {
      Self(Mutex::new(Vec::new()))
   }

   fn key(channel: u64, message: u64) -> [u64; 2] {
      [channel.min(message), channel.max(message)]
   }

   fn with<T>(&self, now: Instant, then: impl FnOnce(&mut Vec<([u64; 2], Instant)>) -> T) -> T {
      let mut clicks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
      clicks.retain(|&(_, at)| now.saturating_duration_since(at) < Self::REMEMBERED);
      then(&mut clicks)
   }

   fn add(&self, channel: u64, message: u64, now: Instant) {
      self.with(now, |clicks| {
         clicks.push((Self::key(channel, message), now));
      });
   }

   fn take(&self, channel: u64, message: u64, now: Instant) -> bool {
      let wanted = Self::key(channel, message);
      self.with(now, |clicks| {
         let at = clicks.iter().position(|&(key, _)| key == wanted);
         at.map(|at| clicks.remove(at)).is_some()
      })
   }
}

const MOST: usize = 4;
const NOT_STARTED: u8 = 0;

const STEPS: [PollCall; MOST] = [step::<0>, step::<1>, step::<2>, step::<3>];
static POLLS: [Original<PollCall>; MOST] = [const { Original::new() }; MOST];
static FIELDS: OnceLock<Vec<ReactionCheck>> = OnceLock::new();
static CLICK: Original<ClickCall> = Original::new();
static REACTED: Original<ReactedCall> = Original::new();
static ALWAYS_SUPER: Flag = Flag::off();
static CLICKS: Clicks = Clicks::none();

thread_local! {
   static HAD_NORMAL: Cell<bool> = const { Cell::new(false) };
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let polls = match located::get("reactions::reaction_polls", || {
      reactions::reaction_checks(ix)
   }) {
      Ok(polls) if polls.len() <= MOST => polls,
      Ok(polls) => {
         return log::warn!(
            "super reactions: {} reaction futures are more than {MOST}",
            polls.len()
         );
      },
      Err(err) => return log::warn!("super reactions: {err}, each reaction stays what it is"),
   };
   match located::get("reactions::burst_entry", || {
      reactions::super_entry(ix, &polls)
   }) {
      Ok(found) => unsafe {
         if REACTED.at_entry(
            image,
            found.has_reacted,
            reacted,
            "super reactions, check for your own",
         ) && CLICK.at_entry(
            image,
            found.entry,
            clicked,
            "super reactions, what a press does",
         ) {
            log::info!("super reactions: following presses at {:#x}", found.entry);
         }
      },
      Err(err) => log::warn!("super reactions: {err}, they look plain until Discord answers"),
   }
   let polls = FIELDS.get_or_init(|| polls);
   for ((original, step), poll) in POLLS.iter().zip(STEPS).zip(polls) {
      if unsafe { original.at_builder(image, poll.poll, step, "super reactions") } {
         log::info!(
            "super reactions: following what a reaction does at {:#x}",
            poll.poll
         );
      }
   }
}

pub fn ready() -> bool {
   POLLS.iter().any(Original::is_hooked)
}

pub fn enable(on: bool) {
   ALWAYS_SUPER.turn(on);
}

const fn is_no(argument: usize) -> bool {
   argument.to_le_bytes()[0] == 0
}

unsafe extern "C" fn clicked(
   pane: usize,
   channel: u64,
   message: u64,
   emoji: usize,
   as_super: usize,
   location: usize,
   only_add: usize,
   cx: usize,
) {
   let click = CLICK.function();
   let turns_super = ALWAYS_SUPER.is_on() && is_no(as_super);
   if turns_super && is_no(only_add) {
      CLICKS.add(channel, message, Instant::now());
   }
   let as_super = if turns_super { 1 } else { as_super };
   unsafe {
      click(
         pane, channel, message, emoji, as_super, location, only_add, cx,
      )
   }
}

unsafe extern "C" fn reacted(client: *const c_void, asked: *const Asked, caller: usize) -> bool {
   let check = REACTED.function();
   let ask = || unsafe { check(client, asked, caller) };
   let (channel, message, as_super) = unsafe {
      let asked = &*asked;
      (*asked.channel, *asked.message, asked.as_super)
   };
   let ours = CLICKS.take(channel, message, Instant::now());
   HAD_NORMAL.set(false);
   if !ours {
      return ask();
   }
   unsafe { as_super.write(0) };
   let normal = ask();
   unsafe { as_super.write(1) };
   HAD_NORMAL.set(normal);
   normal
}

const fn kind(adds: u8, had_normal: bool, always_super: bool) -> Option<u8> {
   match adds {
      0 if had_normal => Some(0),
      1 if always_super => Some(1),
      _ => None,
   }
}

unsafe extern "C" fn step<const N: usize>(out: *mut u8, future: *mut u8, cx: *mut c_void) {
   let poll = POLLS[N].function();
   let had_normal = HAD_NORMAL.take();
   let fields = FIELDS.wait()[N];
   unsafe {
      let burst = future.offset(fields.burst);
      if future.offset(fields.state).read() == NOT_STARTED
         && let Some(kind) = kind(burst.add(1).read(), had_normal, ALWAYS_SUPER.is_on())
      {
         burst.write(kind);
      }
      poll(out, future, cx);
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_click_is_taken_once_in_either_order_and_expires() {
      let clicks = Clicks::none();
      let start = Instant::now();
      clicks.add(1, 2, start);
      assert!(!clicks.take(1, 3, start));
      assert!(clicks.take(2, 1, start));
      assert!(!clicks.take(1, 2, start));
      clicks.add(1, 2, start);
      assert!(!clicks.take(1, 2, start + Duration::from_secs(61)));
   }

   #[test]
   fn removing_a_normal_reaction_stays_normal() {
      assert_eq!(kind(0, true, true), Some(0));
      assert_eq!(kind(0, false, true), None);
      assert_eq!(kind(1, false, true), Some(1));
      assert_eq!(kind(1, true, false), None);
   }

   #[test]
   fn only_the_lowest_byte_is_the_answer() {
      assert!(is_no(0xAB00));
      assert!(!is_no(0x1));
   }
}
