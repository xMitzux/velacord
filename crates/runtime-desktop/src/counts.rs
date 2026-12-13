use std::{
   str::FromStr,
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   Found,
   locate::counts::{
      self,
      Badges,
      FRIENDS_BADGE,
      FriendRequests,
      MESSAGE_REQUESTS_BADGE,
      TALLIES,
   },
};

type BadgeFn = unsafe extern "C" fn(*mut u8, *const u8, usize, u32, usize, usize) -> *mut u8;
type RowBadgeFn = unsafe extern "C" fn(*mut u8, u32, usize) -> *mut u8;
type CountFn = unsafe extern "C" fn(*const u8) -> u32;
type TallyFn = unsafe extern "C" fn(*mut u64, *const u8) -> *mut u64;

const TALLY_INCOMING: usize = 1;
const TALLY_SUMMED: usize = 2;

const STATE_COUNT: u32 = 2;
const STATE_NONE: u32 = 0;

static HIDE_FRIEND_REQUESTS: AtomicBool = AtomicBool::new(false);
static HIDE_MESSAGE_REQUESTS: AtomicBool = AtomicBool::new(false);
const BADGES: usize = 2;
static BADGE: [OnceLock<BadgeFn>; BADGES] = [const { OnceLock::new() }; BADGES];
const BADGE_DETOURS: [BadgeFn; BADGES] = [badge::<0>, badge::<1>];
static ROW_BADGE: [OnceLock<RowBadgeFn>; BADGES] = [const { OnceLock::new() }; BADGES];
static FRIEND_REQUESTS: OnceLock<CountFn> = OnceLock::new();
static MESSAGE_REQUESTS: OnceLock<CountFn> = OnceLock::new();
static HOME_COUNT: OnceLock<CountFn> = OnceLock::new();
static HOME_INLINES_FRIENDS: AtomicBool = AtomicBool::new(false);
static TALLY: [OnceLock<TallyFn>; TALLIES] = [const { OnceLock::new() }; TALLIES];
const TALLY_DETOURS: [TallyFn; TALLIES] = [tally::<0>, tally::<1>];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Count {
   FriendRequests,
   MessageRequests,
}

impl FromStr for Count {
   type Err = ();

   fn from_str(name: &str) -> Result<Self, ()> {
      match name {
         "friendRequests" => Ok(Self::FriendRequests),
         "messageRequests" => Ok(Self::MessageRequests),
         _ => Err(()),
      }
   }
}

#[derive(Clone, Copy)]
enum Returns {
   Registers,
   Slot,
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::PENDING_COUNTS.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("pending counts: {err}, the counts stay");
         return;
      },
   };
   let home = crate::located::get("counts::home_count", || {
      counts::home_count(ix, &found)
   });
   let home_state = crate::located::get("counts::home_badge", || {
      counts::home_badge(ix, &found)
   });
   let tallies = crate::located::get("counts::relationship_counts", || {
      counts::relationship_counts(ix)
   });

   attach_badges(image, &found.badges);
   if let Some(original) = unsafe {
      attach::<CountFn>(
         image,
         Ok(found.friend_requests),
         friend_requests as *const () as usize,
         Returns::Registers,
      )
   } {
      let _ = FRIEND_REQUESTS.set(original);
   }
   let _ = MESSAGE_REQUESTS
      .set(unsafe { std::mem::transmute::<usize, CountFn>(found.message_requests) });
   if let Ok(home) = &home {
      let subtracts = match home.friend_requests {
         FriendRequests::Inlined | FriendRequests::Tallied => true,
         FriendRequests::Called => false,
      };
      HOME_INLINES_FRIENDS.store(subtracts, Ordering::Release);
   }
   if let Some(original) = unsafe {
      attach::<CountFn>(
         image,
         home.map(|home| home.func),
         home_count as *const () as usize,
         Returns::Registers,
      )
   } {
      let _ = HOME_COUNT.set(original);
   }
   let calls_friends = home_state
      .as_ref()
      .is_ok_and(|home| home.friend_requests == FriendRequests::Called);
   if !calls_friends
      && let Some(original) = unsafe {
         attach::<home_badge::Original>(
            image,
            home_state.map(|home| home.func),
            home_badge::detour_addr(),
            Returns::Registers,
         )
      }
   {
      home_badge::set(original);
   }
   let tallies = match tallies {
      Ok(tallies) => tallies,
      Err(err) => {
         log::warn!("pending counts: {err}");
         return;
      },
   };
   for (index, &func) in tallies.iter().enumerate() {
      if let Some(original) = unsafe {
         attach::<TallyFn>(
            image,
            Ok(func),
            TALLY_DETOURS[index] as usize,
            Returns::Slot,
         )
      } {
         let _ = TALLY[index].set(original);
      }
   }
}

fn attach_badges(image: &Image<'static>, badges: &Badges) {
   match badges {
      Badges::ById(funcs) => {
         for (index, &func) in funcs.iter().take(BADGES).enumerate() {
            if let Some(original) = unsafe {
               attach::<BadgeFn>(
                  image,
                  Ok(func),
                  BADGE_DETOURS[index] as usize,
                  Returns::Slot,
               )
            } {
               let _ = BADGE[index].set(original);
            }
         }
      },
      &Badges::PerRow {
         friends,
         message_requests,
      } => {
         let rows: [(usize, RowBadgeFn); BADGES] = [
            (friends, row_badge::<FRIENDS_ROW>),
            (message_requests, row_badge::<MESSAGE_REQUESTS_ROW>),
         ];
         for (index, (func, detour)) in rows.into_iter().enumerate() {
            if let Some(original) =
               unsafe { attach::<RowBadgeFn>(image, Ok(func), detour as usize, Returns::Slot) }
            {
               let _ = ROW_BADGE[index].set(original);
            }
         }
      },
   }
}

unsafe fn attach<F: Copy>(
   image: &Image<'static>,
   func: Found<usize>,
   detour: usize,
   returns: Returns,
) -> Option<F> {
   let func = func
      .map_err(|err| log::warn!("pending counts: {err}"))
      .ok()?;
   let original = match returns {
      Returns::Registers => unsafe { crate::hook::<F>(image, func, detour, "pending counts") },
      Returns::Slot => unsafe { crate::hook_sret::<F>(image, func, detour, "pending counts") },
   }?;
   log::info!("pending counts: hooked @ {func:#x}");
   Some(original)
}

pub fn hide(hidden: impl IntoIterator<Item = Count>) {
   let (mut friends, mut requests) = (false, false);
   for count in hidden {
      match count {
         Count::FriendRequests => friends = true,
         Count::MessageRequests => requests = true,
      }
   }
   let friends_changed = HIDE_FRIEND_REQUESTS.swap(friends, Ordering::AcqRel) != friends;
   let requests_changed = HIDE_MESSAGE_REQUESTS.swap(requests, Ordering::AcqRel) != requests;
   if friends_changed || requests_changed {
      crate::accessories::invalidate_discord_windows();
   }
}

extern "C" fn badge<const N: usize>(
   out: *mut u8,
   id: *const u8,
   id_len: usize,
   count: u32,
   cx: usize,
   window: usize,
) -> *mut u8 {
   let original = *BADGE[N].wait();
   let id_bytes = unsafe { std::slice::from_raw_parts(id, id_len) };
   let hidden = id_bytes == FRIENDS_BADGE && HIDE_FRIEND_REQUESTS.load(Ordering::Acquire)
      || id_bytes == MESSAGE_REQUESTS_BADGE && HIDE_MESSAGE_REQUESTS.load(Ordering::Acquire);
   let count = if hidden { 0 } else { count };
   unsafe { original(out, id, id_len, count, cx, window) }
}

const FRIENDS_ROW: usize = 0;
const MESSAGE_REQUESTS_ROW: usize = 1;

extern "C" fn row_badge<const ROW: usize>(out: *mut u8, count: u32, flag: usize) -> *mut u8 {
   let original = *ROW_BADGE[ROW].wait();
   let hide = if ROW == FRIENDS_ROW { &HIDE_FRIEND_REQUESTS } else { &HIDE_MESSAGE_REQUESTS };
   let count = if hide.load(Ordering::Acquire) { 0 } else { count };
   unsafe { original(out, count, flag) }
}

extern "C" fn friend_requests(store: *const u8) -> u32 {
   if HIDE_FRIEND_REQUESTS.load(Ordering::Acquire) {
      return 0;
   }
   let original = *FRIEND_REQUESTS.wait();
   unsafe { original(store) }
}

extern "C" fn home_count(store: *const u8) -> u32 {
   let count = unsafe { (*HOME_COUNT.wait())(store) };
   let count = if HOME_INLINES_FRIENDS.load(Ordering::Acquire) {
      without_friend_requests(store, count)
   } else {
      count
   };
   without_message_requests(store, count)
}

extern "C" fn tally<const N: usize>(out: *mut u64, store: *const u8) -> *mut u64 {
   let returned = unsafe { (*TALLY[N].wait())(out, store) };
   if HIDE_FRIEND_REQUESTS.load(Ordering::Acquire) {
      unsafe {
         *out.add(TALLY_SUMMED) += *out.add(TALLY_INCOMING);
         *out.add(TALLY_INCOMING) = 0;
      }
   }
   returned
}

fn without_friend_requests(store: *const u8, count: u32) -> u32 {
   match FRIEND_REQUESTS.get() {
      Some(requests) if HIDE_FRIEND_REQUESTS.load(Ordering::Acquire) => {
         count.saturating_sub(unsafe { requests(store) })
      },
      _ => count,
   }
}

fn without_message_requests(store: *const u8, count: u32) -> u32 {
   match MESSAGE_REQUESTS.get() {
      Some(requests) if HIDE_MESSAGE_REQUESTS.load(Ordering::Acquire) => {
         count.saturating_sub(unsafe { requests(store) })
      },
      _ => count,
   }
}

fn badge_without_friend_requests(store: *const u8, state: u32, count: u32) -> (u32, u32) {
   if state != STATE_COUNT {
      return (state, count);
   }
   let count = without_friend_requests(store, count);
   (if count == 0 { STATE_NONE } else { STATE_COUNT }, count)
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
mod home_badge {
   use std::sync::OnceLock;

   #[repr(C)]
   pub struct Pair {
      state: u64,
      count: u64,
   }

   pub type Original = unsafe extern "C" fn(*const u8, usize) -> Pair;

   static ORIGINAL: OnceLock<Original> = OnceLock::new();

   pub fn detour_addr() -> usize {
      detour as *const () as usize
   }

   pub fn set(original: Original) {
      let _ = ORIGINAL.set(original);
   }

   #[expect(
      clippy::cast_possible_truncation,
      reason = "the badge returns each u32 in a 64-bit register"
   )]
   extern "C" fn detour(store: *const u8, arg: usize) -> Pair {
      let pair = unsafe { (*ORIGINAL.wait())(store, arg) };
      let (state, count) =
         super::badge_without_friend_requests(store, pair.state as u32, pair.count as u32);
      Pair {
         state: u64::from(state),
         count: u64::from(count),
      }
   }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod home_badge {
   use std::sync::atomic::{
      AtomicUsize,
      Ordering,
   };

   pub type Original = usize;

   static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

   pub fn detour_addr() -> usize {
      shim as *const () as usize
   }

   pub fn set(original: Original) {
      ORIGINAL.store(original, Ordering::Release);
   }

   extern "C" fn adjust(store: *const u8, state: u32, count: u32) -> u64 {
      let (state, count) = super::badge_without_friend_requests(store, state, count);
      u64::from(state) | u64::from(count) << 32
   }

   #[unsafe(naked)]
   extern "C" fn shim() {
      core::arch::naked_asm!(
         "push rbx",
         "sub rsp, 32",
         "mov rbx, rcx",
         "call qword ptr [rip + {original}]",
         "mov rcx, rbx",
         "mov r8d, edx",
         "mov edx, eax",
         "call {adjust}",
         "mov rdx, rax",
         "shr rdx, 32",
         "add rsp, 32",
         "pop rbx",
         "ret",
         original = sym ORIGINAL,
         adjust = sym adjust,
      );
   }
}
