use std::{
   ffi::c_void,
   sync::atomic::{
      AtomicUsize,
      Ordering::Relaxed,
   },
};

use super::objc::{
   Id,
   NOTHING,
   class,
   tell,
};
use crate::{
   Shortcut,
   keys,
   tray,
};

const COMMAND: usize = 1 << 20;
const OPTION: usize = 1 << 19;
const CONTROL: usize = 1 << 18;
const SHIFT: usize = 1 << 17;

const F1: u16 = 122;
const LETTERS: [u8; 47] = *b"ASDFHGZXCV BQWERYT123465 97 80 OU IP LJ K    NM";

const KEY_WENT_DOWN: u64 = 1 << 10;
const SHARED_BLOCK: i32 = 1 << 28;

#[repr(C)]
struct Block {
   kind:    *const c_void,
   flags:   i32,
   unused:  i32,
   run:     extern "C" fn(*const Self, Id) -> Id,
   details: &'static Details,
}

#[repr(C)]
struct Details {
   unused: usize,
   size:   usize,
}

static DETAILS: Details = Details {
   unused: 0,
   size:   size_of::<Block>(),
};

unsafe extern "C" {
   static _NSConcreteGlobalBlock: c_void;
}

pub fn start() {
   let block = Box::leak(Box::new(Block {
      kind:    &raw const _NSConcreteGlobalBlock,
      flags:   SHARED_BLOCK,
      unused:  0,
      run:     on_key,
      details: &DETAILS,
   }));
   let listening = unsafe {
      tell!(
         class(c"NSEvent"),
         c"addLocalMonitorForEventsMatchingMask:handler:",
         KEY_WENT_DOWN => u64,
         &raw const *block => *const Block;
         Id
      )
   };
   if listening.is_null() {
      log::info!("keys: macOS doesn't let Velacord watch them");
   } else {
      log::info!("keys: Command-Shift-X is for the DevTools");
   }
}

extern "C" fn on_key(_block: *const Block, event: Id) -> Id {
   let (code, held, repeats) = unsafe {
      (
         tell!(event, c"keyCode"; u16),
         tell!(event, c"modifierFlags"; usize),
         tell!(event, c"isARepeat"; bool),
      )
   };
   if is_ours(code, held & (SHIFT | CONTROL | OPTION | COMMAND), repeats) {
      NOTHING
   } else {
      event
   }
}

fn is_ours(code: u16, held: usize, repeats: bool) -> bool {
   static LAST_TAKEN: AtomicUsize = AtomicUsize::new(usize::MAX);

   if code == F1 && keys::is_f1_ours() {
      return true;
   }
   let letter = LETTERS
      .get(usize::from(code))
      .copied()
      .filter(|&letter| letter != b' ');
   if letter == Some(b'X') && held == COMMAND | SHIFT {
      log::info!("shortcuts: key x");
      crate::run_beside("velacord-shortcut", tray::bring_up_devtools);
      return true;
   }
   let pressed = held | usize::from(code);
   if repeats {
      return LAST_TAKEN.load(Relaxed) == pressed;
   }
   let taken = letter.is_some_and(|key| {
      held & CONTROL == 0
         && keys::taken_by_plugin(Shortcut {
            key,
            ctrl: held & COMMAND != 0,
            shift: held & SHIFT != 0,
            alt: held & OPTION != 0,
         })
   });
   if taken {
      LAST_TAKEN.store(pressed, Relaxed);
   }
   taken
}
