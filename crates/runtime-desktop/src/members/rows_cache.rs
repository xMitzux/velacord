use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::{
      HashSet,
      VecDeque,
   },
   mem,
   sync::{
      LazyLock,
      Mutex,
      atomic::{
         AtomicU32,
         AtomicUsize,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::rows;

use crate::{
   detour::Original,
   host::{
      WORD,
      word_at,
   },
   located::{
      self,
      LazyIndex,
   },
   redraw,
   switches::locked,
};

mod table;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
   Members,
   Channels,
}

type DrawRow = unsafe extern "C" fn(usize, *const u8, usize, usize) -> usize;

static DRAW_ROW: Original<DrawRow> = Original::new();

thread_local! {
   static DRAWING: Cell<Option<table::List>> = const { Cell::new(None) };
   static KEPT: RefCell<Vec<(table::List, List)>> = const { RefCell::new(Vec::new()) };
}

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let draw_row = match located::get("rows::list_row", || rows::list_row(ix)) {
      Ok(draw_row) => draw_row,
      Err(err) => {
         log::warn!(
            "desktop members: list rows not found, member list updates on scroll only: {err}"
         );
         return;
      },
   };
   let what = "desktop members: list row hook failed";
   unsafe { DRAW_ROW.at_entry(image, draw_row, on_row, what) };
}

unsafe extern "C" fn on_row(a0: usize, drawn: *const u8, a2: usize, a3: usize) -> usize {
   const LIST: usize = 12 * WORD;

   let list = (!drawn.is_null()).then(|| unsafe { word_at(drawn, LIST) });
   let list = list.filter(|&list| list != 0);
   let outer = DRAWING.replace(list.map(table::List::at));
   let out = unsafe { DRAW_ROW.function()(a0, drawn, a2, a3) };
   DRAWING.set(outer);
   out
}

static SHOWN: Mutex<VecDeque<(u64, List)>> = Mutex::new(VecDeque::new());

pub fn shown(list: List) -> HashSet<u64> {
   locked(&SHOWN)
      .iter()
      .filter(|&&(_, on)| on == list)
      .map(|&(id, _)| id)
      .collect()
}

fn note_shown(id: u64, list: List) {
   const MOST: usize = 512;

   let mut shown = locked(&SHOWN);
   if shown.contains(&(id, list)) {
      return;
   }
   if shown.len() == MOST {
      shown.pop_front();
   }
   shown.push_back((id, list));
}

static TABLE: AtomicUsize = AtomicUsize::new(0);

fn table() -> Option<usize> {
   Some(TABLE.load(Ordering::Relaxed)).filter(|&table| table != 0)
}

struct Searches(AtomicU32);

impl Searches {
   const MOST: u32 = 4000;

   fn next(&self) -> Option<u32> {
      let count = |before| (before < Self::MOST).then_some(before + 1);
      let before = self
         .0
         .try_update(Ordering::Relaxed, Ordering::Relaxed, count);
      before.ok().map(|before| before + 1)
   }
}

fn table_in(list: table::List) -> Option<usize> {
   static SEARCHES: Searches = Searches(AtomicU32::new(0));

   if let Some(table) = table() {
      return Some(table);
   }
   let search = SEARCHES.next()?;
   let shown = &shown(List::Members) | &shown(List::Channels);
   let found = table::find(list, &shown);
   match found {
      Some(found) => {
         TABLE.store(found, Ordering::Relaxed);
         log::info!("desktop members: list row table at {found:#x} after {search} rows");
      },
      None if search == Searches::MOST => {
         log::warn!(
            "desktop members: list row table not found, member list updates on scroll only"
         );
      },
      None => {},
   }
   found
}

pub fn adopt_current(id: u64, list: List) {
   let drawing = DRAWING.get();
   let table = drawing.and_then(table_in);
   note_shown(id, list);
   if let Some((drawing, table)) = drawing.zip(table)
      && unsafe { drawing.is_alive(table) }
   {
      KEPT.with_borrow_mut(|kept| keep(kept, drawing, list));
   }
}

fn keep(kept: &mut Vec<(table::List, List)>, drawing: table::List, list: List) {
   const MOST: usize = 8;

   if kept.contains(&(drawing, list)) {
      return;
   }
   unsafe { drawing.keep() };
   kept.push((drawing, list));
   let mut same = kept.iter().enumerate().filter(|(_, (_, on))| *on == list);
   if let Some((oldest, _)) = same.next()
      && same.count() >= MOST
   {
      let (gone, _) = kept.remove(oldest);
      unsafe { gone.let_go() };
   }
}

#[derive(Default)]
struct Changed {
   everyone: bool,
   people:   HashSet<u64>,
   groups:   bool,
   channels: bool,
}

impl Changed {
   fn is_on(&self, list: List) -> bool {
      match list {
         List::Members => self.everyone || self.groups || !self.people.is_empty(),
         List::Channels => self.channels,
      }
   }

   fn add(&mut self, other: Self) {
      self.everyone |= other.everyone;
      self.groups |= other.groups;
      self.channels |= other.channels;
      self.people.extend(other.people);
   }
}

static CHANGED: LazyLock<Mutex<Changed>> = LazyLock::new(Mutex::default);

pub fn mark(person: Option<u64>) {
   let mut changed = locked(&CHANGED);
   match person {
      Some(person) => {
         changed.people.insert(person);
      },
      None => changed.everyone = true,
   }
}

pub fn mark_channels() {
   locked(&CHANGED).channels = true;
}

pub fn mark_groups() {
   locked(&CHANGED).groups = true;
}

pub fn flush() -> Vec<(u32, u32)> {
   let changed = mem::take(&mut *locked(&CHANGED));
   let Some(table) = table() else {
      return Vec::new();
   };
   let people = if changed.groups {
      shown(List::Members)
   } else {
      HashSet::new()
   };
   let (rows, was_busy) =
      KEPT.with_borrow(|kept| unsafe { outdated(kept, table, &changed, &people) });
   if was_busy {
      locked(&CHANGED).add(changed);
      redraw::retry_soon();
   }
   rows
}

unsafe fn outdated(
   kept: &[(table::List, List)],
   table: usize,
   changed: &Changed,
   people: &HashSet<u64>,
) -> (Vec<(u32, u32)>, bool) {
   let mut rows = Vec::new();
   let mut was_busy = false;
   for &(drawn, list) in kept {
      if !changed.is_on(list) || !unsafe { drawn.is_alive(table) } {
         continue;
      }
      if unsafe { drawn.is_borrowed() } {
         was_busy = true;
         continue;
      }
      let is_group = |id: &u64| changed.groups && !people.contains(id);
      let all = unsafe { drawn.rows(table) };
      let stale = all.filter(|row| {
         let id = &row.id();
         list == List::Channels || changed.everyone || changed.people.contains(id) || is_group(id)
      });
      rows.extend(stale.map(|row| row.draw_again()));
   }
   (rows, was_busy)
}

#[cfg(test)]
mod tests {
   use super::{
      table::tests::Fake,
      *,
   };

   const AT: usize = 0x448;
   const PERSON: u64 = 1 << 60 | 5;
   const GROUP: u64 = 12;

   #[test]
   fn the_search_for_the_table_ends() {
      let searches = Searches(AtomicU32::new(Searches::MOST - 2));
      let next = [(); 4].map(|()| searches.next());
      assert_eq!(next, [
         Some(Searches::MOST - 1),
         Some(Searches::MOST),
         None,
         None
      ]);
   }

   #[test]
   fn only_changed_rows_are_drawn_again() {
      let people = HashSet::from([PERSON]);
      let waiting = |changed: Changed, list| {
         let fake = Fake::with([Some(PERSON), None, Some(GROUP), None]);
         let kept = [(fake.list(), list)];
         let (rows, was_busy) = unsafe { outdated(&kept, AT, &changed, &people) };
         assert!(!was_busy);
         assert_eq!(rows.len(), fake.waiting());
         rows.len()
      };
      let everyone = || {
         Changed {
            everyone: true,
            ..Changed::default()
         }
      };
      let person = |person| {
         Changed {
            people: HashSet::from([person]),
            ..Changed::default()
         }
      };
      let groups = Changed {
         groups: true,
         ..Changed::default()
      };
      let channels = Changed {
         channels: true,
         ..Changed::default()
      };
      assert_eq!(waiting(Changed::default(), List::Members), 0);
      assert_eq!(waiting(everyone(), List::Members), 2);
      assert_eq!(waiting(everyone(), List::Channels), 0);
      assert_eq!(waiting(person(PERSON), List::Members), 1);
      assert_eq!(waiting(person(PERSON + 1), List::Members), 0);
      assert_eq!(waiting(groups, List::Members), 1);
      assert_eq!(waiting(channels, List::Channels), 2);
   }

   #[test]
   fn a_list_in_use_waits_for_the_next_time() {
      let mut fake = Fake::with([Some(PERSON), None, None, None]);
      fake.borrow(1);
      let mut changed = Changed::default();
      changed.add(Changed {
         people: HashSet::from([PERSON]),
         ..Changed::default()
      });
      let kept = [(fake.list(), List::Members)];
      let (rows, was_busy) = unsafe { outdated(&kept, AT, &changed, &HashSet::new()) };
      assert!(rows.is_empty() && was_busy);
      assert_eq!(fake.waiting(), 0);
   }

   #[test]
   fn the_oldest_list_of_a_kind_is_let_go() {
      let fakes = [const { [None; 4] }; 10].map(Fake::with);
      let mut kept = Vec::new();
      keep(&mut kept, fakes[9].list(), List::Channels);
      for fake in &fakes[..9] {
         keep(&mut kept, fake.list(), List::Members);
         keep(&mut kept, fake.list(), List::Members);
      }
      let weak = fakes.each_ref().map(Fake::weak);
      assert_eq!(weak, [1, 2, 2, 2, 2, 2, 2, 2, 2, 2]);
      assert_eq!(kept.len(), 9);
   }
}
