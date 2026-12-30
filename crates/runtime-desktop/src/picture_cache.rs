use std::{
   collections::hash_map::RandomState,
   ffi::c_void,
   hash::{
      BuildHasher,
      Hasher,
   },
   mem,
   sync::{
      Arc,
      Mutex,
      OnceLock,
      PoisonError,
   },
};

use phoenix_sigs::locate::image::{
   ForgetMedia,
   ForgetSteps,
};

type Forget = unsafe extern "C" fn(*const Text, usize, *mut c_void);
type Decoded = unsafe extern "C" fn(*const Text, usize, *mut c_void) -> usize;
type Fill = unsafe extern "C" fn(*mut Set, *const Text, *const Text);
type Fetched = unsafe extern "C" fn(*mut Set, *mut c_void) -> usize;
type Tell = unsafe extern "C" fn(*mut Set, *mut c_void);
type DropSet = unsafe extern "C" fn(*mut Set);

#[repr(C, align(16))]
struct Set {
   table: [usize; 4],
   keys:  [u64; 2],
}

#[derive(Clone, Copy)]
struct Steps {
   decoded: Decoded,
   table:   [usize; 4],
   fill:    Fill,
   fetched: Fetched,
   tell:    Tell,
   drop:    DropSet,
}

#[derive(Clone, Copy)]
enum Way {
   Whole(Forget),
   Steps(Steps),
}

impl Steps {
   unsafe fn new(found: &ForgetSteps) -> Option<Self> {
      let table = match found.empty_set {
         Some(at) => {
            let bytes =
               phoenix_hook::x86::copy_from_process(at, 32).filter(|bytes| bytes.len() == 32)?;
            let mut words = bytes
               .chunks_exact(8)
               .map(|word| word.try_into().map_or(0, usize::from_le_bytes));
            let table = [words.next()?, words.next()?, words.next()?, words.next()?];
            if table[0] == 0 || table[1..] != [0; 3] {
               return None;
            }
            table
         },
         None => [0; 4],
      };
      Some(unsafe {
         Self {
            decoded: mem::transmute::<usize, Decoded>(found.decoded),
            table,
            fill: mem::transmute::<usize, Fill>(found.fill),
            fetched: mem::transmute::<usize, Fetched>(found.fetched),
            tell: mem::transmute::<usize, Tell>(found.tell),
            drop: mem::transmute::<usize, DropSet>(found.drop_set),
         }
      })
   }

   unsafe fn run(&self, urls: &[Text], app: *mut c_void) {
      let seed = RandomState::new();
      let mut set = Set {
         table: self.table,
         keys:  [0_u8, 1].map(|salt| {
            let mut hasher = seed.build_hasher();
            hasher.write_u8(salt);
            hasher.finish()
         }),
      };
      let range = urls.as_ptr_range();
      unsafe {
         let decoded = (self.decoded)(urls.as_ptr(), urls.len(), app);
         (self.fill)(&raw mut set, range.start, range.end);
         let fetched = (self.fetched)(&raw mut set, app);
         if decoded.wrapping_add(fetched) != 0 {
            (self.tell)(&raw mut set, app);
         }
         (self.drop)(&raw mut set);
      }
   }
}

#[repr(C)]
struct Text {
   room: usize,
   text: *const u8,
   len:  usize,
}

static FORGET: OnceLock<Way> = OnceLock::new();
static OLD: Mutex<Vec<Arc<str>>> = Mutex::new(Vec::new());

pub fn install(ix: &crate::located::LazyMap<'_>) {
   match crate::located::FORGET_MEDIA.get(ix) {
      Ok(ForgetMedia::Whole(forget)) => {
         let _ = FORGET.set(Way::Whole(unsafe {
            mem::transmute::<usize, Forget>(forget)
         }));
      },
      Ok(ForgetMedia::Inlined(steps)) => {
         match unsafe { Steps::new(&steps) } {
            Some(steps) => {
               let _ = FORGET.set(Way::Steps(steps));
            },
            None => {
               log::warn!(
                  "background picture: the empty set does not read, replaced pictures stay in \
                   memory"
               );
            },
         }
      },
      Err(err) => log::warn!("background picture: {err}, replaced pictures stay in memory"),
   }
}

pub fn forget(urls: impl Iterator<Item = Arc<str>>) {
   if FORGET.get().is_none() {
      return;
   }
   let mut old = OLD.lock().unwrap_or_else(PoisonError::into_inner);
   old.extend(urls);
   let nothing = old.is_empty();
   drop(old);
   if !nothing {
      crate::redraw::kick();
   }
}

pub fn waiting() -> bool {
   FORGET.get().is_some()
      && !OLD
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .is_empty()
}

pub fn free(app: *mut c_void) {
   let Some(forget) = FORGET.get() else { return };
   let old = mem::take(&mut *OLD.lock().unwrap_or_else(PoisonError::into_inner));
   let urls = old
      .iter()
      .map(|url| {
         Text {
            room: url.len(),
            text: url.as_ptr(),
            len:  url.len(),
         }
      })
      .collect::<Vec<_>>();
   match forget {
      Way::Whole(forget) => unsafe { forget(urls.as_ptr(), urls.len(), app) },
      Way::Steps(steps) => unsafe { steps.run(&urls, app) },
   }
}
