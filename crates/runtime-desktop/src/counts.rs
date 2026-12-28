use std::{
   slice,
   str::FromStr,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   Found,
   locate::counts::{
      self,
      Badges,
      FRIENDS_BADGE,
      MESSAGE_REQUESTS_BADGE,
      TALLIES,
   },
};

use crate::{
   accessories::invalidate_discord_windows,
   detour::{
      Original,
      function_at,
   },
   located::{
      self,
      LazyIndex,
      PENDING_COUNTS,
   },
   switches::Flag,
};

type NamedBadgeFn = unsafe extern "C" fn(*mut u8, *const u8, usize, u32, usize, usize) -> *mut u8;
type RowBadgeFn = unsafe extern "C" fn(*mut u8, u32, usize) -> *mut u8;
type CountFn = unsafe extern "C" fn(*const u8) -> u32;
type HomeBadgeFn = unsafe fn(*const u8, usize) -> (u32, u32);
type TallyFn = unsafe extern "C" fn(*mut Tally, *const u8) -> *mut Tally;

#[repr(C)]
struct Tally {
   first:    u64,
   incoming: u64,
   summed:   u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Count {
   FriendRequests,
   MessageRequests,
}

const FRIENDS: usize = Count::FriendRequests as usize;
const REQUESTS: usize = Count::MessageRequests as usize;
const NO_BADGE: u32 = 0;
const NUMBER: u32 = 2;

const NAMED_BADGES: [NamedBadgeFn; 2] = [named_badge::<0>, named_badge::<1>];
const TALLY_FNS: [TallyFn; TALLIES] = [tally::<0>, tally::<1>];

static HIDDEN: [Flag; 2] = [const { Flag::off() }; 2];
static NAMED_BADGE: [Original<NamedBadgeFn>; 2] = [const { Original::new() }; 2];
static ROW_BADGE: [Original<RowBadgeFn>; 2] = [const { Original::new() }; 2];
static FRIEND_COUNT: Original<CountFn> = Original::new();
static REQUEST_COUNT: OnceLock<CountFn> = OnceLock::new();
static HOME_COUNT: Original<CountFn> = Original::new();
static HOME_ADDS_FRIENDS: Flag = Flag::off();
static HOME_BADGE: Original<HomeBadgeFn> = Original::new();
static TALLY: [Original<TallyFn>; TALLIES] = [const { Original::new() }; TALLIES];

impl FromStr for Count {
   type Err = ();

   fn from_str(name: &str) -> Result<Self, ()> {
      if name == "friendRequests" {
         Ok(Self::FriendRequests)
      } else if name == "messageRequests" {
         Ok(Self::MessageRequests)
      } else {
         Err(())
      }
   }
}

fn is_hidden(count: usize) -> bool {
   HIDDEN[count].is_on()
}

fn shown(count: usize, number: u32) -> u32 {
   if is_hidden(count) { 0 } else { number }
}

const WHAT: &str = "pending counts";

fn place(found: Found<usize>, hook: impl FnOnce(usize) -> bool) {
   match found {
      Ok(place) if hook(place) => log::info!("{WHAT}: hooked @ {place:#x}"),
      Ok(_) => {},
      Err(err) => log::warn!("{WHAT}: {err}"),
   }
}

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let found = match PENDING_COUNTS.get(ix) {
      Ok(found) => found,
      Err(err) => return log::warn!("{WHAT}: {err}, the counts stay"),
   };
   let home_count_at = located::get("counts::home_count", || counts::home_count(ix, &found));
   let home_badge_at = located::get("counts::home_badge", || counts::home_badge(ix, &found));
   let tallies = located::get("counts::relationship_counts", || {
      counts::relationship_counts(ix)
   });
   unsafe {
      match &found.badges {
         Badges::ById(places) => {
            for ((original, own), &at) in NAMED_BADGE.iter().zip(NAMED_BADGES).zip(places) {
               place(Ok(at), |at| original.at_builder(image, at, own, WHAT));
            }
         },
         Badges::PerRow(rows) => {
            place(Ok(rows.friends), |at| {
               ROW_BADGE[FRIENDS].at_builder(image, at, row_badge::<FRIENDS>, WHAT)
            });
            place(Ok(rows.requests), |at| {
               ROW_BADGE[REQUESTS].at_builder(image, at, row_badge::<REQUESTS>, WHAT)
            });
         },
      }
      place(Ok(found.counters.friends), |at| {
         FRIEND_COUNT.at_entry(image, at, friend_count, WHAT)
      });
      REQUEST_COUNT.get_or_init(|| function_at(found.counters.requests));
      place(
         home_count_at.map(|home| {
            HOME_ADDS_FRIENDS.turn(!home.calls_counter);
            home.func
         }),
         |at| HOME_COUNT.at_entry(image, at, home_count, WHAT),
      );
      if !home_badge_at.as_ref().is_ok_and(|home| home.calls_counter) {
         place(home_badge_at.map(|home| home.func), |at| {
            HOME_BADGE.at_entry(image, at, home_badge, WHAT)
         });
      }
      match tallies {
         Ok(places) => {
            for ((original, own), at) in TALLY.iter().zip(TALLY_FNS).zip(places) {
               place(Ok(at), |at| original.at_builder(image, at, own, WHAT));
            }
         },
         Err(err) => log::warn!("{WHAT}: {err}"),
      }
   }
}

pub fn hide(hidden: impl IntoIterator<Item = Count>) {
   let mut wanted = [false; 2];
   for count in hidden {
      wanted[count as usize] = true;
   }
   let changed = HIDDEN
      .iter()
      .zip(wanted)
      .filter(|(flag, on)| flag.turn(*on))
      .count();
   if changed > 0 {
      invalidate_discord_windows();
   }
}

unsafe extern "C" fn named_badge<const N: usize>(
   out: *mut u8,
   name: *const u8,
   name_len: usize,
   number: u32,
   cx: usize,
   window: usize,
) -> *mut u8 {
   let build = NAMED_BADGE[N].function();
   let which = match unsafe { slice::from_raw_parts(name, name_len) } {
      FRIENDS_BADGE => Some(FRIENDS),
      MESSAGE_REQUESTS_BADGE => Some(REQUESTS),
      _ => None,
   };
   let number = which.map_or(number, |which| shown(which, number));
   unsafe { build(out, name, name_len, number, cx, window) }
}

unsafe extern "C" fn row_badge<const COUNT: usize>(
   out: *mut u8,
   number: u32,
   flag: usize,
) -> *mut u8 {
   let build = ROW_BADGE[COUNT].function();
   unsafe { build(out, shown(COUNT, number), flag) }
}

unsafe extern "C" fn friend_count(store: *const u8) -> u32 {
   if is_hidden(FRIENDS) {
      return 0;
   }
   let count = FRIEND_COUNT.function();
   unsafe { count(store) }
}

fn without(which: usize, count: Option<CountFn>, store: *const u8, total: u32) -> u32 {
   match count {
      Some(count) if is_hidden(which) => total.saturating_sub(unsafe { count(store) }),
      _ => total,
   }
}

fn without_friends(store: *const u8, total: u32) -> u32 {
   without(FRIENDS, FRIEND_COUNT.known(), store, total)
}

unsafe extern "C" fn home_count(store: *const u8) -> u32 {
   let count = HOME_COUNT.function();
   let all = unsafe { count(store) };
   let total = if HOME_ADDS_FRIENDS.is_on() {
      without_friends(store, all)
   } else {
      all
   };
   without(REQUESTS, REQUEST_COUNT.get().copied(), store, total)
}

unsafe fn home_badge(store: *const u8, rest: usize) -> (u32, u32) {
   let badge = HOME_BADGE.function();
   match unsafe { badge(store, rest) } {
      (NUMBER, number) => {
         let left = without_friends(store, number);
         (if left > 0 { NUMBER } else { NO_BADGE }, left)
      },
      other => other,
   }
}

unsafe extern "C" fn tally<const N: usize>(out: *mut Tally, store: *const u8) -> *mut Tally {
   let count = TALLY[N].function();
   let written = unsafe { count(out, store) };
   if is_hidden(FRIENDS) {
      let tally = unsafe { &mut *out };
      tally.summed += std::mem::take(&mut tally.incoming);
   }
   written
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn names_from_plugins_are_known() {
      assert!("friendRequests".parse() == Ok(Count::FriendRequests));
      assert!("messageRequests".parse() == Ok(Count::MessageRequests));
      assert!("friends".parse::<Count>().is_err());
   }

   #[cfg(target_arch = "x86_64")]
   #[test]
   fn a_home_badge_travels_in_two_registers() {
      #[unsafe(naked)]
      extern "C" fn discords() {
         core::arch::naked_asm!("mov eax, 2", "mov edx, 7", "ret");
      }
      #[unsafe(naked)]
      extern "C" fn sum_of_ours() -> u64 {
         core::arch::naked_asm!(
            "sub rsp, 40",
            "call {ours}",
            "shl rdx, 32",
            "mov eax, eax",
            "or rax, rdx",
            "add rsp, 40",
            "ret",
            ours = sym ours,
         );
      }
      unsafe fn ours(_: *const u8, _: usize) -> (u32, u32) {
         (2, 9)
      }
      let badge: HomeBadgeFn = function_at(discords as *const () as usize);
      assert_eq!(unsafe { badge(std::ptr::null(), 0) }, (2, 7));
      let same: HomeBadgeFn = ours;
      assert_eq!(unsafe { same(std::ptr::null(), 0) }, (2, 9));
      assert_eq!(sum_of_ours(), 2 | 9 << 32);
   }
}
