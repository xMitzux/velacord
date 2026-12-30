use std::{
   collections::HashSet,
   ffi::c_void,
   mem::MaybeUninit,
   ptr,
   thread::{
      self,
      ThreadId,
   },
};

use phoenix_sigs::locate::gpui::{
   AfterUpdate,
   BorrowOfApp,
   NoticeToView,
   SlotsOfEntities,
};

use super::queue::EntityNumber;
use crate::{
   detour::function_at,
   host::WORD,
};

type Notify = unsafe extern "C" fn(*mut c_void, u32, u32);
type Finish = unsafe extern "C" fn(*mut c_void);
type ReleaseHold = unsafe extern "C" fn(*const *mut c_void);

pub struct Places {
   pub view:     NoticeToView,
   pub app:      BorrowOfApp,
   notify:       Notify,
   after_change: Finish,
   after_update: Finish,
   release_hold: ReleaseHold,
}

impl Places {
   pub const fn new(view: NoticeToView, app: BorrowOfApp) -> Self {
      let (AfterUpdate::App(after) | AfterUpdate::Itself(after)) = app.after;
      Self {
         notify: function_at(view.notify),
         after_change: function_at(app.finish),
         after_update: function_at(after),
         release_hold: function_at(app.release_hold),
         view,
         app,
      }
   }

   pub fn boxed_entities(&self) -> Option<&SlotsOfEntities> {
      let slots = &self.app.entities;
      let head = slots.free.at < WORD && slots.generation + size_of::<u32>() <= WORD;
      let is_a_box = slots.stride == WORD + size_of::<[usize; 2]>();
      (head && is_a_box).then_some(slots)
   }
}

pub struct App {
   counted: usize,
   thread:  ThreadId,
}

const unsafe fn is_used(counted: *const usize) -> bool {
   !matches!(unsafe { counted.read() }, 0 | usize::MAX)
}

impl App {
   pub unsafe fn seen(app: *mut c_void, places: &BorrowOfApp) -> Option<Self> {
      if app.is_null() {
         return None;
      }
      let counted = unsafe { app.byte_add(places.itself).cast::<*mut usize>().read() };
      let is_its_own = counted.wrapping_byte_add(places.cell.app).cast() == app;
      if counted.is_null() || counted.addr() == usize::MAX || !is_its_own {
         return None;
      }
      (unsafe { counted.read() } != 0).then(|| {
         Self {
            counted: counted.expose_provenance(),
            thread:  thread::current().id(),
         }
      })
   }

   const fn counted(&self) -> *mut usize {
      ptr::with_exposed_provenance_mut(self.counted)
   }

   pub const unsafe fn keep(&self) -> bool {
      let weak = unsafe { self.counted().add(1) };
      let more = unsafe { weak.read() }.checked_add(1);
      if let Some(more) = more {
         unsafe { weak.write(more) };
      }
      more.is_some()
   }

   pub fn is_on_this_thread(&self) -> bool {
      self.thread == thread::current().id()
   }

   pub fn pointer(&self, places: &BorrowOfApp) -> Option<*mut c_void> {
      let counted = self.counted();
      let open = self.is_on_this_thread() && unsafe { is_used(counted) };
      open.then(|| unsafe { counted.byte_add(places.cell.app).cast() })
   }

   pub const fn borrow(&self, places: &'static Places) -> Turn {
      let fields = &places.app;
      let cell = self.counted().cast::<c_void>();
      unsafe {
         if !is_used(self.counted()) {
            return Turn::Closed;
         }
         if cell.byte_add(fields.cell.flag).cast::<isize>().read() != 0 {
            return Turn::Busy;
         }
         if cell.byte_add(fields.cell.quitting).cast::<u8>().read() != 0 {
            return Turn::Closed;
         }
         let borrowed = Borrowed { places, cell };
         borrowed.count(1);
         borrowed.mark(-1);
         Turn::Ours(borrowed)
      }
   }
}

pub enum Turn {
   Ours(Borrowed),
   Busy,
   Closed,
}

pub struct Borrowed {
   places: &'static Places,
   cell:   *mut c_void,
}

impl Borrowed {
   pub const fn app(&self) -> *mut c_void {
      unsafe { self.cell.byte_add(self.places.app.cell.app) }
   }

   const unsafe fn count(&self, change: isize) -> usize {
      let strong = self.cell.cast::<usize>();
      unsafe {
         strong.write(strong.read().wrapping_add_signed(change));
         strong.read()
      }
   }

   const unsafe fn mark(&self, borrowed: isize) {
      let flag = unsafe { self.cell.byte_add(self.places.app.cell.flag) };
      unsafe { flag.cast::<isize>().write(borrowed) };
   }

   pub fn update(&self, change: impl FnOnce(*mut c_void)) -> bool {
      let (places, app) = (self.places, self.app());
      let fields = &places.app;
      unsafe {
         let depth = app.byte_add(fields.depth).cast::<usize>();
         let Some(deeper) = depth.read().checked_add(1) else {
            return false;
         };
         depth.write(deeper);
         change(app);
         (places.after_change)(app);
         let after = match fields.after {
            AfterUpdate::App(_) => app,
            AfterUpdate::Itself(_) => app.byte_add(fields.itself).cast::<*mut c_void>().read(),
         };
         (places.after_update)(after);
      }
      true
   }

   pub fn redraw(&self, stale: HashSet<EntityNumber>) -> (bool, HashSet<EntityNumber>) {
      let (places, app) = (self.places, self.app());
      let is_there = |id: &EntityNumber| unsafe { is_still_up(app, &places.app.entities, *id) };
      let (live, dead) = stale
         .into_iter()
         .partition::<HashSet<_>, _>(|id| is_there(id));
      let drawn = !live.is_empty()
         && self.update(|app| {
            for id in live {
               unsafe { (places.notify)(app, id.generation(), id.idx()) };
            }
         });
      (drawn, dead)
   }
}

impl Drop for Borrowed {
   fn drop(&mut self) {
      unsafe {
         self.mark(0);
         if self.count(-1) == 0 {
            (self.places.release_hold)(&raw const self.cell);
         }
      }
   }
}

unsafe fn slots(app: *mut c_void, places: &SlotsOfEntities) -> Option<(*const u8, usize)> {
   let map = unsafe { app.byte_add(places.map) };
   let (first, len) = unsafe {
      (
         map.byte_add(places.list.ptr).cast::<*const u8>().read(),
         map.byte_add(places.list.len).cast::<usize>().read(),
      )
   };
   let fits = len
      .checked_mul(places.stride)
      .is_some_and(|bytes| isize::try_from(bytes).is_ok());
   (fits && !first.is_null()).then_some((first, len))
}

unsafe fn generation(slot: *const u8, places: &SlotsOfEntities) -> Option<u32> {
   unsafe {
      let is_free = slot.add(places.free.at).read() & places.free.mask != 0;
      let generation = slot.add(places.generation).cast::<[u8; 4]>();
      (!is_free).then(|| u32::from_ne_bytes(generation.read()))
   }
}

pub unsafe fn is_still_up(app: *mut c_void, places: &SlotsOfEntities, id: EntityNumber) -> bool {
   let Some((first, len)) = (unsafe { slots(app, places) }) else {
      return false;
   };
   let idx = id.idx() as usize;
   idx < len
      && unsafe { generation(first.add(idx * places.stride), places) } == Some(id.generation())
}

#[repr(C)]
struct Kind {
   id:     [u64; 2],
   unused: MaybeUninit<u64>,
}

type KindOf = unsafe extern "C" fn(*const c_void) -> Kind;

pub unsafe fn of_kind(
   app: *mut c_void,
   places: &SlotsOfEntities,
   wanted: [u64; 2],
) -> Vec<(u64, [u64; 2])> {
   const KIND_OF: usize = 3;

   let slots = (!app.is_null()).then(|| unsafe { slots(app, places) });
   let Some((first, len)) = slots.flatten() else {
      return Vec::new();
   };
   let kind_at = |idx: usize| unsafe {
      let slot = first.add(idx * places.stride);
      let generation = generation(slot, places)?;
      let entity = slot.cast::<c_void>().byte_add(WORD);
      let [value, methods] = entity.cast::<[*const c_void; 2]>().read();
      if value.is_null() || methods.is_null() {
         return None;
      }
      let kind_of = methods.cast::<Option<KindOf>>().add(KIND_OF).read()?;
      let id = EntityNumber::new(generation, u32::try_from(idx).ok()?);
      Some((id.to_id(), kind_of(value).id))
   };
   let is_wanted = |[first, second]: [u64; 2]| wanted == [first.min(second), first.max(second)];
   (0..len)
      .filter_map(kind_at)
      .filter(|&(_, kind)| is_wanted(kind))
      .collect()
}
