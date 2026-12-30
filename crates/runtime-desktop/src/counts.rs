use std::{
   slice,
   str::FromStr,
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   Found,
   locate::counts::{
      self,
      Badges,
      FRIENDS_MARK,
      REQUESTS_MARK,
      TALLIES,
   },
};

use crate::{
   accessories::redraw_all_windows,
   detour::Original,
   gpui::{
      Make1,
      Make2,
   },
   located::{
      self,
      LazyMap,
      OrWarn as _,
      PENDING_COUNTS,
   },
   switches::{
      Chosen,
      Flag,
   },
};

type NamedBadgeCall = unsafe extern "C" fn(*mut u8, *const u8, usize, u32, usize, usize) -> *mut u8;
type RowBadgeCall = Make2<u8, u32, usize>;
type CountCall = unsafe extern "C" fn(*const u8) -> u32;
type HomeBadgeCall = unsafe fn(*const u8, usize) -> (u32, u32);
type TallyCall = Make1<Tally, *const u8>;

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

const NAMED_BADGES: [NamedBadgeCall; 2] = [named_badge::<0>, named_badge::<1>];
const TALLY_FNS: [TallyCall; TALLIES] = [tally::<0>, tally::<1>];

static HIDDEN: Chosen = Chosen::none();
static NAMED_BADGE: [Original<NamedBadgeCall>; 2] = [const { Original::new() }; 2];
static BADGE_OF_ROW: [Original<RowBadgeCall>; 2] = [const { Original::new() }; 2];
static FRIEND_COUNT: Original<CountCall> = Original::new();
static REQUEST_COUNT: Original<CountCall> = Original::new();
static COUNT_AT_HOME: Original<CountCall> = Original::new();
static HOME_ADDS_FRIENDS: Flag = Flag::off();
static BADGE_AT_HOME: Original<HomeBadgeCall> = Original::new();
static TALLY: [Original<TallyCall>; TALLIES] = [const { Original::new() }; TALLIES];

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

fn shown(count: usize, number: u32) -> u32 {
   if HIDDEN.has(1 << count) { 0 } else { number }
}

const WHAT: &str = "pending counts";

fn place(found: Found<usize>, hook: impl FnOnce(usize) -> bool) {
   match found {
      Ok(place) if hook(place) => log::info!("{WHAT}: hooked @ {place:#x}"),
      Ok(_) => {},
      Err(err) => log::warn!("{WHAT}: {err}"),
   }
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let Some(found) = PENDING_COUNTS
      .get(ix)
      .or_warn(WHAT, "counts are left alone")
   else {
      return;
   };
   let home_count_at = located::get("counts::count_at_home", || {
      counts::count_at_home(ix, &found)
   });
   let home_badge_at = located::get("counts::badge_at_home", || {
      counts::badge_at_home(ix, &found)
   });
   let tallies = located::get("counts::friend_tallies", || counts::friend_tallies(ix));
   unsafe {
      match &found.badges {
         Badges::ById(places) => {
            for ((original, own), &at) in NAMED_BADGE.iter().zip(NAMED_BADGES).zip(places) {
               place(Ok(at), |at| original.at_builder(image, at, own, WHAT));
            }
         },
         Badges::PerRow(rows) => {
            place(Ok(rows.friends), |at| {
               BADGE_OF_ROW[FRIENDS].at_builder(image, at, badge_of_row::<FRIENDS>, WHAT)
            });
            place(Ok(rows.requests), |at| {
               BADGE_OF_ROW[REQUESTS].at_builder(image, at, badge_of_row::<REQUESTS>, WHAT)
            });
         },
      }
      place(Ok(found.counters.friends), |at| {
         FRIEND_COUNT.at_entry(image, at, friend_count, WHAT)
      });
      REQUEST_COUNT.point_at(found.counters.requests);
      place(
         home_count_at.map(|home| {
            HOME_ADDS_FRIENDS.turn(!home.calls_counter);
            home.func
         }),
         |at| COUNT_AT_HOME.at_entry(image, at, count_at_home, WHAT),
      );
      if !home_badge_at.as_ref().is_ok_and(|home| home.calls_counter) {
         place(home_badge_at.map(|home| home.func), |at| {
            BADGE_AT_HOME.at_entry(image, at, badge_at_home, WHAT)
         });
      }
      let tallies = tallies.or_warn(WHAT, "").into_iter().flatten();
      for ((original, own), at) in TALLY.iter().zip(TALLY_FNS).zip(tallies) {
         place(Ok(at), |at| original.at_builder(image, at, own, WHAT));
      }
   }
}

pub fn hide(hidden: impl IntoIterator<Item = Count>) {
   if HIDDEN.choose(hidden.into_iter().map(|count| 1 << count as u8)) {
      redraw_all_windows();
   }
}

unsafe extern "C" fn named_badge<const N: usize>(
   out: *mut u8,
   name: *const u8,
   name_span: usize,
   number: u32,
   cx: usize,
   window: usize,
) -> *mut u8 {
   let build = NAMED_BADGE[N].function();
   let which = match unsafe { slice::from_raw_parts(name, name_span) } {
      FRIENDS_MARK => Some(FRIENDS),
      REQUESTS_MARK => Some(REQUESTS),
      _ => None,
   };
   let number = which.map_or(number, |which| shown(which, number));
   unsafe { build(out, name, name_span, number, cx, window) }
}

unsafe extern "C" fn badge_of_row<const COUNT: usize>(
   out: *mut u8,
   number: u32,
   flag: usize,
) -> *mut u8 {
   let build = BADGE_OF_ROW[COUNT].function();
   unsafe { build(out, shown(COUNT, number), flag) }
}

unsafe extern "C" fn friend_count(store: *const u8) -> u32 {
   if HIDDEN.has(1 << FRIENDS) {
      return 0;
   }
   let count = FRIEND_COUNT.function();
   unsafe { count(store) }
}

fn without(which: usize, count: Option<CountCall>, store: *const u8, total: u32) -> u32 {
   match count {
      Some(count) if HIDDEN.has(1 << which) => total.saturating_sub(unsafe { count(store) }),
      _ => total,
   }
}

fn without_friends(store: *const u8, total: u32) -> u32 {
   without(FRIENDS, FRIEND_COUNT.known(), store, total)
}

unsafe extern "C" fn count_at_home(store: *const u8) -> u32 {
   let count = COUNT_AT_HOME.function();
   let all = unsafe { count(store) };
   let total = if HOME_ADDS_FRIENDS.is_on() {
      without_friends(store, all)
   } else {
      all
   };
   without(REQUESTS, REQUEST_COUNT.known(), store, total)
}

unsafe fn badge_at_home(store: *const u8, rest: usize) -> (u32, u32) {
   let badge = BADGE_AT_HOME.function();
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
   if HIDDEN.has(1 << FRIENDS) {
      let tally = unsafe { &mut *out };
      tally.summed += std::mem::take(&mut tally.incoming);
   }
   written
}

#[cfg(test)]
mod tests {
   use super::*;
   #[cfg(target_arch = "x86_64")]
   use crate::detour::function_at;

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
      let badge: HomeBadgeCall = function_at(discords as *const () as usize);
      assert_eq!(unsafe { badge(std::ptr::null(), 0) }, (2, 7));
      let same: HomeBadgeCall = ours;
      assert_eq!(unsafe { same(std::ptr::null(), 0) }, (2, 9));
      assert_eq!(sum_of_ours(), 2 | 9 << 32);
   }
}
