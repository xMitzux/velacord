use std::{
   cell::Cell,
   ffi::c_void,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::reactions::{
   self,
   BurstEntry,
   ReactionPoll,
};

type PollFn = unsafe extern "C" fn(*mut u8, *mut u8, *mut c_void);
type EntryFn = unsafe extern "C" fn(usize, u64, u64, usize, usize, usize, usize, usize);
type CheckFn = unsafe extern "C" fn(*const c_void, *const CheckArgs, usize) -> bool;

#[repr(C)]
struct CheckArgs {
   channel: *const u64,
   message: *const u64,
   emoji:   *const c_void,
   burst:   *mut u8,
}

const UNRESUMED: u8 = 0;
const MARK_TTL: Duration = Duration::from_secs(60);

const DETOURS: [PollFn; 4] = [detour::<0>, detour::<1>, detour::<2>, detour::<3>];
static POLLS: [OnceLock<(PollFn, ReactionPoll)>; 4] = [
   OnceLock::new(),
   OnceLock::new(),
   OnceLock::new(),
   OnceLock::new(),
];
static ENTRY: OnceLock<EntryFn> = OnceLock::new();
static CHECK: OnceLock<CheckFn> = OnceLock::new();
static ON: AtomicBool = AtomicBool::new(false);
static MARKS: Mutex<Vec<(u64, u64, Instant)>> = Mutex::new(Vec::new());

thread_local! {
   static REMOVE_NORMAL: Cell<bool> = const { Cell::new(false) };
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let polls = match crate::located::get("reactions::reaction_polls", || {
      reactions::reaction_polls(ix)
   }) {
      Ok(polls) => polls,
      Err(err) => {
         log::warn!("super reactions: {err}, reactions keep their kind");
         return;
      },
   };
   if polls.len() > DETOURS.len() {
      log::warn!(
         "super reactions: {} reaction futures, expected at most {}",
         polls.len(),
         DETOURS.len()
      );
      return;
   }
   match crate::located::get("reactions::burst_entry", || {
      reactions::burst_entry(ix, &polls)
   }) {
      Ok(found) => install_entry(image, found),
      Err(err) => log::warn!("super reactions: {err}, they draw plain until Discord's echo"),
   }
   for ((poll, detour), slot) in polls.into_iter().zip(DETOURS).zip(&POLLS) {
      if let Some(original) = unsafe {
         crate::hook_sret::<PollFn>(
            image,
            poll.poll,
            detour as *const () as usize,
            "super reactions",
         )
      } {
         let _ = slot.set((original, poll));
         log::info!(
            "super reactions: hooked the reaction future @ {:#x}",
            poll.poll
         );
      }
   }
}

fn install_entry(image: &Image<'static>, found: BurstEntry) {
   let Some(check) = (unsafe {
      crate::hook::<CheckFn>(
         image,
         found.has_reacted,
         has_reacted as *const () as usize,
         "super reactions: has-reacted check",
      )
   }) else {
      return;
   };
   let _ = CHECK.set(check);
   if let Some(original) = unsafe {
      crate::hook::<EntryFn>(
         image,
         found.entry,
         entry as *const () as usize,
         "super reactions: pane entry",
      )
   } {
      let _ = ENTRY.set(original);
      log::info!(
         "super reactions: hooked the pane entry @ {:#x}",
         found.entry
      );
   }
}

pub fn ready() -> bool {
   POLLS.iter().any(|slot| slot.get().is_some())
}

pub fn enable(on: bool) {
   ON.store(on, Ordering::Release);
}

unsafe extern "C" fn entry(
   pane: usize,
   channel: u64,
   message: u64,
   emoji: usize,
   burst: usize,
   location: usize,
   add_only: usize,
   cx: usize,
) {
   let original = *ENTRY.wait();
   let burst = if ON.load(Ordering::Acquire) && burst.to_le_bytes()[0] == 0 {
      if add_only.to_le_bytes()[0] == 0 {
         mark(channel, message);
      }
      1
   } else {
      burst
   };
   unsafe { original(pane, channel, message, emoji, burst, location, add_only, cx) }
}

unsafe extern "C" fn has_reacted(
   client: *const c_void,
   args: *const CheckArgs,
   caller: usize,
) -> bool {
   let original = *CHECK.wait();
   REMOVE_NORMAL.set(false);
   let (channel, message, burst) = unsafe { (*(*args).channel, *(*args).message, (*args).burst) };
   if !unmark(channel, message) {
      return unsafe { original(client, args, caller) };
   }
   let normal = unsafe {
      *burst = 0;
      let normal = original(client, args, caller);
      *burst = 1;
      normal
   };
   REMOVE_NORMAL.set(normal);
   normal
}

unsafe extern "C" fn detour<const N: usize>(out: *mut u8, future: *mut u8, cx: *mut c_void) {
   let &(original, found) = POLLS[N].wait();
   let remove_normal = REMOVE_NORMAL.take();
   unsafe {
      let burst = future.offset(found.burst);
      let add = *future.offset(found.burst + 1);
      if *future.offset(found.state) == UNRESUMED {
         if remove_normal && add == 0 {
            *burst = 0;
         } else if ON.load(Ordering::Acquire) && add == 1 {
            *burst = 1;
         }
      }
   }
   unsafe { original(out, future, cx) }
}

fn mark(channel: u64, message: u64) {
   let mut marks = MARKS.lock().unwrap_or_else(PoisonError::into_inner);
   marks.retain(|&(_, _, at)| at.elapsed() < MARK_TTL);
   marks.push((channel, message, Instant::now()));
}

fn unmark(channel: u64, message: u64) -> bool {
   let mut marks = MARKS.lock().unwrap_or_else(PoisonError::into_inner);
   marks.retain(|&(_, _, at)| at.elapsed() < MARK_TTL);
   let Some(at) = marks
      .iter()
      .position(|&(a, b, _)| (a, b) == (channel, message) || (b, a) == (channel, message))
   else {
      return false;
   };
   marks.remove(at);
   true
}
