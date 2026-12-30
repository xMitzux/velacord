use std::{
   cell::RefCell,
   collections::BTreeSet,
   ffi::c_void,
   mem,
   num::NonZeroUsize,
   ptr::NonNull,
   sync::{
      Mutex,
      PoisonError,
      atomic::{
         AtomicPtr,
         Ordering,
      },
   },
};

use crate::{
   Error,
   image::Image,
   memory::{
      self,
      Patch,
   },
   opening::{
      self,
      JUMP,
      Moved,
   },
   process,
};

static HOOKED: Mutex<BTreeSet<usize>> = Mutex::new(BTreeSet::new());

thread_local! {
   static WAITING: RefCell<Option<Vec<Patch>>> = const { RefCell::new(None) };
}

pub struct Inline {
   target:   usize,
   original: NonZeroUsize,
   jump:     [u8; JUMP],
   before:   [u8; JUMP],
}

pub struct HookWatch {
   pub(crate) addr: usize,
   pub(crate) hook: Inline,
}

impl HookWatch {
   #[must_use]
   pub const fn addr(&self) -> usize {
      self.addr
   }

   pub unsafe fn remove(self) -> Result<(), Error> {
      unsafe { self.hook.detach() }
   }
}

impl Inline {
   pub unsafe fn attach_within(
      target: NonNull<c_void>,
      detour: NonNull<c_void>,
      original: &AtomicPtr<c_void>,
   ) -> Result<Self, Error> {
      let image = process::image_at(target.addr().get());
      unsafe { Self::attach_in(image.as_ref(), target, detour, Some(original)) }
   }

   pub(crate) unsafe fn attach_in(
      image: Option<&Image<'_>>,
      target: NonNull<c_void>,
      detour: NonNull<c_void>,
      slot: Option<&AtomicPtr<c_void>>,
   ) -> Result<Self, Error> {
      let target = target.addr().get();
      let refused = |reason: String| Error::Attach { target, reason };
      if !hooked().insert(target) {
         return Err(refused("it already has a hook".to_owned()));
      }
      let placed = place(image, target, detour.addr().get()).map_err(refused).and_then(|(hook, patch)| {
         if let Some(slot) = slot {
            slot.store(hook.original().as_ptr(), Ordering::Release);
         }
         unsafe { now_or_together(patch) }.map(|()| hook)
      });
      if placed.is_err() {
         hooked().remove(&target);
         if let Some(slot) = slot {
            slot.store(std::ptr::null_mut(), Ordering::Release);
         }
      }
      placed
   }

   #[must_use]
   pub const fn original(&self) -> NonNull<c_void> {
      NonNull::without_provenance(self.original)
   }

   pub unsafe fn detach(self) -> Result<(), Error> {
      let Self { target, jump, before, .. } = self;
      if !never_placed(target) {
         let now = process::copy_from_process(target, JUMP);
         if now.is_none_or(|now| now != jump) {
            return Err(Error::Detach { target, reason: "something else changed it".to_owned() });
         }
         let steps = opening::halfway(target, jump);
         unsafe { memory::place(&[Patch { at: target, code: before, steps }]) }?;
      }
      hooked().remove(&target);
      Ok(())
   }
}

fn hooked() -> std::sync::MutexGuard<'static, BTreeSet<usize>> {
   HOOKED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn place(image: Option<&Image<'_>>, target: usize, detour: usize) -> Result<(Inline, Patch), String> {
   let before = process::copy_from_process(target, JUMP).and_then(|bytes| bytes.try_into().ok());
   let before = before.ok_or("nothing is mapped there")?;
   let Moved { original, jump, steps } = opening::moved(image, target, detour)?;
   let original = NonZeroUsize::new(original).ok_or("there is no way back")?;
   Ok((Inline { target, original, jump, before }, Patch { at: target, code: jump, steps }))
}

unsafe fn now_or_together(patch: Patch) -> Result<(), Error> {
   let patch = WAITING.with_borrow_mut(|waiting| match waiting {
      Some(waiting) => {
         waiting.push(patch);
         None
      },
      None => Some(patch),
   });
   patch.map_or(Ok(()), |patch| unsafe { memory::place(&[patch]) })
}

fn never_placed(target: usize) -> bool {
   WAITING.with_borrow_mut(|waiting| {
      let Some(waiting) = waiting else {
         return false;
      };
      let before = waiting.len();
      waiting.retain(|patch| patch.at != target);
      waiting.len() < before
   })
}

struct Gathering;

impl Gathering {
   fn place(&self) -> Vec<Error> {
      let waiting = WAITING.with_borrow_mut(mem::take).unwrap_or_default();
      let placed = unsafe { memory::place(&waiting) };
      if placed.is_ok() {
         return Vec::new();
      }
      let alone = waiting.into_iter().filter_map(|patch| {
         let at = patch.at;
         let refused = unsafe { memory::place(&[patch]) }.err()?;
         hooked().remove(&at);
         Some(refused)
      });
      alone.collect()
   }
}

impl Drop for Gathering {
   fn drop(&mut self) {
      drop(self.place());
   }
}

pub fn together<T>(work: impl FnOnce() -> T) -> (T, Vec<Error>) {
   if WAITING.with_borrow(Option::is_some) {
      return (work(), Vec::new());
   }
   WAITING.set(Some(Vec::new()));
   let gathering = Gathering;
   let done = work();
   let refused = gathering.place();
   (done, refused)
}

#[cfg(test)]
mod tests {
   use std::{
      hint::black_box,
      ptr,
      sync::atomic::{
         AtomicBool,
         AtomicU32,
      },
      thread,
   };

   use super::*;

   type Sum = extern "C" fn(u32, u32) -> u32;
   #[cfg(x86_desktop)]
   type Run = extern "win64" fn(u32) -> u32;
   #[cfg(not(x86_desktop))]
   type Run = extern "C" fn(u32) -> u32;

   macro_rules! detour {
      ($name:ident, $original:ident, $add:literal) => {
         static $original: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

         #[cfg(x86_desktop)]
         extern "win64" fn $name(input: u32) -> u32 {
            let original: Run = unsafe { std::mem::transmute($original.load(Ordering::Acquire)) };
            original(input) + $add
         }

         #[cfg(not(x86_desktop))]
         extern "C" fn $name(input: u32) -> u32 {
            let original: Run = unsafe { std::mem::transmute($original.load(Ordering::Acquire)) };
            original(input) + $add
         }
      };
   }

   fn at(addr: usize) -> NonNull<c_void> {
      NonNull::new(addr as *mut c_void).unwrap()
   }

   #[cfg(windows)]
   fn page_with(code: &[u8]) -> usize {
      let page = process::runnable(None, 0x4000).unwrap();
      unsafe { process::write_new_code(page, code) };
      page
   }

   #[cfg(unix)]
   fn page_with(code: &[u8]) -> usize {
      use libc::{
         MAP_ANON,
         MAP_FAILED,
         MAP_PRIVATE,
         PROT_EXEC,
         PROT_READ,
         PROT_WRITE,
      };
      const LEN: usize = 0x4000;
      unsafe {
         let page = libc::mmap(ptr::null_mut(), LEN, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
         assert_ne!(page, MAP_FAILED);
         ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len());
         assert_eq!(libc::mprotect(page, LEN, PROT_READ | PROT_EXEC), 0);
         process::code_changed(page.addr(), LEN);
         page.addr()
      }
   }

   fn written(code: &[u8]) -> (usize, Run) {
      let page = page_with(code);
      (page, unsafe { std::mem::transmute::<usize, Run>(page) })
   }

   #[cfg(x86_desktop)]
   const PROGRAMS: [(&str, &[u8]); 7] = [
      ("a short branch", &[0x31, 0xC0, 0x85, 0xC9, 0x74, 3, 0x8D, 0x41, 9, 0xC3]),
      ("a loop onto itself", &[0xFF, 0xC9, 0x7F, 0xFC, 0x89, 0xC8, 0xF7, 0xD0, 0x83, 0xE0, 7, 0xC3]),
      ("a number behind the code", &[0x8B, 0x05, 3, 0, 0, 0, 1, 0xC8, 0xC3, 0x40, 0, 0, 0]),
      ("a comparison with one", &[0x83, 0x3D, 6, 0, 0, 0, 0x40, 0x0F, 0x94, 0xC0, 0x0F, 0xB6, 0xC0, 0xC3]),
      (
         "a call",
         &[0x48, 0x83, 0xEC, 0x28, 0xE8, 5, 0, 0, 0, 0x48, 0x83, 0xC4, 0x28, 0xC3, 0x8D, 0x41, 5, 0xC3],
      ),
      ("a jump away", &[0xEB, 3, 0xCC, 0xCC, 0xCC, 0x8D, 0x41, 6, 0xC3]),
      ("four bytes", &[0x8D, 0x41, 1, 0xC3, 0xCC]),
   ];

   #[cfg(x86_desktop)]
   fn programs() -> Vec<(&'static str, Vec<u8>)> {
      PROGRAMS.iter().map(|(name, code)| (*name, code.to_vec())).collect()
   }

   #[cfg(arm64_desktop)]
   fn programs() -> Vec<(&'static str, Vec<u8>)> {
      const PUSH: u32 = 0xA9BF_7BFD;
      const POP: u32 = 0xA8C1_7BFD;
      const ADD_FIVE: u32 = 0x1100_1400;
      const ADD_ONE: u32 = 0x1100_0400;
      const RET: u32 = 0xD65F_03C0;
      const NOP: u32 = 0xD503_201F;
      let programs: [(&str, &[u32]); 7] = [
         ("a branch on zero", &[0x3400_0080, ADD_FIVE, NOP, NOP, RET]),
         ("a loop onto itself", &[0x7100_0400, 0x54FF_FFEC, ADD_FIVE, NOP, RET]),
         ("a number behind the code", &[0x1800_00A1, 0x0B01_0000, NOP, NOP, RET, 0x40]),
         ("an address", &[0x1000_00A1, 0xB940_0021, 0x0B01_0000, NOP, RET, 0x40]),
         ("a call", &[PUSH, 0x9400_0004, POP, RET, NOP, ADD_FIVE, RET]),
         ("a branch on a bit", &[0x3700_0080, ADD_FIVE, ADD_ONE, NOP, RET]),
         ("a busy way back", &[0xD280_0111, NOP, NOP, NOP, 0x0B11_0000, RET]),
      ];
      programs.map(|(name, words)| (name, words.iter().flat_map(|word| word.to_le_bytes()).collect())).to_vec()
   }

   #[test]
   fn a_moved_opening_does_what_it_did() {
      detour!(more, ORIGINAL, 1000);
      for (name, code) in programs() {
         let (page, run) = written(&code);
         let inputs = [0, 1, 2, 7, 64];
         let before = inputs.map(|input| run(input));
         let hook = unsafe { Inline::attach_within(at(page), at(more as *const () as usize), &ORIGINAL) };
         let hook = hook.unwrap_or_else(|refused| panic!("{name}: {refused}"));
         assert_eq!(inputs.map(|input| run(input)), before.map(|result| result + 1000), "{name}");
         unsafe { hook.detach() }.unwrap();
         assert_eq!(inputs.map(|input| run(input)), before, "{name}");
      }
   }

   #[test]
   fn running_threads_keep_their_place() {
      const ROUNDS: usize = 400;
      const INSIDE: [u8; 13] = [0xF3, 0x90, 0xF3, 0x90, 0xF3, 0x90, 0x8D, 0x41, 1, 0xC3, 0xCC, 0xCC, 0xCC];
      const INSIDE_ARM: [u32; 5] = [0x1100_0400, 0xD503_3FDF, 0xD503_3FDF, 0xD503_3FDF, 0xD65F_03C0];
      static STOP: AtomicBool = AtomicBool::new(false);
      detour!(more, ORIGINAL, 1000);

      let code = if cfg!(arm64_desktop) {
         INSIDE_ARM.iter().flat_map(|word| word.to_le_bytes()).collect()
      } else {
         INSIDE.to_vec()
      };
      let (page, run) = written(&code);
      let busy = move || {
         let mut seen = [0_usize; 2];
         while !STOP.load(Ordering::Relaxed) {
            match run(1) {
               2 => seen[0] += 1,
               1002 => seen[1] += 1,
               other => panic!("the function returned {other}"),
            }
         }
         seen
      };
      let threads: Vec<_> = (0..4).map(|_| thread::spawn(busy)).collect();
      for _ in 0..ROUNDS {
         let hook = unsafe { Inline::attach_within(at(page), at(more as *const () as usize), &ORIGINAL) }.unwrap();
         thread::yield_now();
         unsafe { hook.detach() }.unwrap();
      }
      STOP.store(true, Ordering::Relaxed);
      for thread in threads {
         let [plain, _] = thread.join().unwrap();
         assert!(plain > 0);
      }
   }

   #[test]
   fn gathered_hooks_start_at_the_end() {
      detour!(more, ORIGINAL, 1000);
      detour!(much_more, OTHER, 2000);
      let code = programs().pop().unwrap().1;
      let ((first, run_first), (second, run_second)) = (written(&code), written(&code));
      let plain = run_first(1);
      let attach = |page: usize, detour: usize, slot: &AtomicPtr<c_void>| {
         unsafe { Inline::attach_within(at(page), at(detour), slot) }.unwrap()
      };
      let (kept, refused) = together(|| {
         let kept = attach(first, more as *const () as usize, &ORIGINAL);
         let (dropped, inner) = together(|| attach(second, much_more as *const () as usize, &OTHER));
         assert!(inner.is_empty());
         assert_eq!((run_first(1), run_second(1)), (plain, plain));
         let again = unsafe { Inline::attach_within(at(first), at(more as *const () as usize), &OTHER) };
         assert!(matches!(again, Err(Error::Attach { .. })));
         unsafe { dropped.detach() }.unwrap();
         kept
      });
      assert!(refused.is_empty());
      assert_eq!((run_first(1), run_second(1)), (plain + 1000, plain));
      unsafe { kept.detach() }.unwrap();
      let again = attach(second, much_more as *const () as usize, &OTHER);
      assert_eq!((run_first(1), run_second(1)), (plain, plain + 2000));
      unsafe { again.detach() }.unwrap();
   }

   #[test]
   fn one_refused_hook_does_not_stop_the_others() {
      detour!(more, ORIGINAL, 1000);
      let (page, run) = written(&programs().pop().unwrap().1);
      let plain = run(1);
      let (hook, refused) = together(|| {
         let nowhere = Patch { at: 0x10, code: [0; JUMP], steps: Vec::new() };
         assert!(unsafe { now_or_together(nowhere) }.is_ok());
         unsafe { Inline::attach_within(at(page), at(more as *const () as usize), &ORIGINAL) }.unwrap()
      });
      assert_eq!((refused.len(), run(1)), (1, plain + 1000));
      unsafe { hook.detach() }.unwrap();
      assert_eq!(run(1), plain);
   }

   #[cfg(windows)]
   #[test]
   fn functions_of_windows_take_a_hook() {
      #[link(name = "kernel32")]
      unsafe extern "system" {
         fn LoadLibraryA(name: *const u8) -> *mut c_void;
         fn GetProcAddress(library: *mut c_void, name: *const u8) -> *const c_void;
      }
      extern "system" fn never() {}

      let wanted = [
         ("kernel32.dll\0", "CreateProcessW\0"),
         ("ws2_32.dll\0", "sendto\0"),
         ("ws2_32.dll\0", "WSASendTo\0"),
         ("ws2_32.dll\0", "WSASendMsg\0"),
         ("ws2_32.dll\0", "closesocket\0"),
         ("dwmapi.dll\0", "DwmFlush\0"),
         ("dcomp.dll\0", "DCompositionWaitForCompositorClock\0"),
      ];
      for (library, name) in wanted {
         let target = unsafe { GetProcAddress(LoadLibraryA(library.as_ptr()), name.as_ptr()) };
         let Some(target) = NonNull::new(target.cast_mut()) else {
            continue;
         };
         let bytes = || process::copy_from_process(target.addr().get(), 16).unwrap();
         let (before, slot) = (bytes(), AtomicPtr::new(ptr::null_mut()));
         let hook = unsafe { Inline::attach_within(target, at(never as *const () as usize), &slot) };
         let hook = hook.unwrap_or_else(|refused| panic!("{name}: {refused}"));
         assert_ne!(bytes(), before);
         unsafe { hook.detach() }.unwrap();
         assert_eq!(bytes(), before, "{name}");
      }
   }

   static CALLED: AtomicU32 = AtomicU32::new(0);
   static ORIGINAL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

   #[inline(never)]
   extern "C" fn sum(left: u32, right: u32) -> u32 {
      let mut total = black_box(left);
      for _ in 0..black_box(right) {
         total = black_box(total + 1);
      }
      total
   }

   extern "C" fn counted(left: u32, right: u32) -> u32 {
      CALLED.fetch_add(1, Ordering::Relaxed);
      let original: Sum = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
      original(left, right) + 100
   }

   #[test]
   fn a_hook_runs_the_detour_and_goes_away_again() {
      let call: Sum = black_box(sum);
      let at = |function: Sum| NonNull::new(function as *mut c_void).unwrap();
      assert_eq!(call(2, 3), 5);

      let hook = unsafe { Inline::attach_within(at(sum), at(counted), &ORIGINAL) }.unwrap();
      assert_eq!((call(2, 3), CALLED.load(Ordering::Relaxed)), (105, 1));
      assert_eq!(hook.original().as_ptr(), ORIGINAL.load(Ordering::Acquire));
      let again = unsafe { Inline::attach_within(at(sum), at(counted), &ORIGINAL) };
      assert!(matches!(again, Err(Error::Attach { .. })), "one address takes one hook");

      unsafe { hook.detach() }.unwrap();
      assert_eq!((call(2, 3), CALLED.load(Ordering::Relaxed)), (5, 1));
   }
}
