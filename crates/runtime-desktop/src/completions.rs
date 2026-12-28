use std::{
   mem::MaybeUninit,
   sync::{
      OnceLock,
      PoisonError,
      RwLock,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   UiRefusal,
   WasmCompletions,
};
use phoenix_sigs::locate::autocomplete::{
   Autocomplete,
   BUILD_ARGS,
};

use crate::{
   detour::{
      Original,
      X86_CODE,
      guarded,
   },
   host::{
      Heap,
      Parts,
      text_at,
   },
   located::{
      AUTOCOMPLETE,
      LazyIndex,
   },
   switches::Flag,
};

type Word = MaybeUninit<usize>;
type BuildFn = unsafe extern "C" fn(
   *mut u8,
   Word,
   Word,
   Word,
   Word,
   Word,
   Word,
   Word,
   Word,
   Word,
   Word,
   Word,
   Word,
   Word,
) -> *mut u8;
const _: () = assert!(BUILD_ARGS == 14);

const SHOWN: usize = 20;
const LONGEST_QUERY: usize = 256;
const LONGEST_LIST: usize = 4096;
const ALIGN: usize = 8;

const ROWS_PER_PLUGIN: usize = 1024;
const ROWS_IN_ALL: usize = 4096;
const BYTES_IN_ALL: usize = 1 << 20;

#[derive(Clone)]
struct Row {
   key:    String,
   name:   String,
   insert: String,
}

struct Offer {
   id:     u64,
   plugin: String,
   rows:   Vec<Row>,
}

impl Offer {
   fn new(added: WasmCompletions) -> Self {
      let rows = added.rows.into_iter().map(|row| {
         Row {
            key:    row.name.to_lowercase(),
            name:   row.name,
            insert: row.insert,
         }
      });
      Self {
         id:     added.id,
         plugin: added.plugin,
         rows:   rows.collect(),
      }
   }

   fn bytes(&self) -> usize {
      let row_bytes = |row: &Row| row.key.len() + row.name.len() + row.insert.len();
      self.rows.iter().map(row_bytes).sum()
   }
}

static LAYOUT: OnceLock<Autocomplete> = OnceLock::new();
static BUILD: Original<BuildFn> = Original::new();
static OFFERS: RwLock<Vec<Offer>> = RwLock::new(Vec::new());
static OFFERED: Flag = Flag::off();

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   if !X86_CODE {
      return;
   }
   let layout = match AUTOCOMPLETE.get(ix) {
      Ok(layout) => layout,
      Err(err) => return log::warn!("autocomplete: {err}"),
   };
   let list = layout.build;
   LAYOUT.get_or_init(|| layout);
   if unsafe { BUILD.at_entry(image, list, build, "autocomplete: hook failed") } {
      log::info!("autocomplete: hooked {list:#x}");
   }
}

pub fn added(completions: WasmCompletions) -> Result<(), UiRefusal> {
   if !BUILD.is_hooked() || Heap::discord().is_none() {
      return Err(UiRefusal::NotFoundInThisBuild);
   }
   let mut offers = OFFERS.write().unwrap_or_else(PoisonError::into_inner);
   offers.push(Offer::new(completions));
   if !within_limits(&offers) {
      offers.pop();
      return Err(UiRefusal::Failed);
   }
   OFFERED.turn(true);
   drop(offers);
   Ok(())
}

pub fn removed(id: u64) {
   let mut offers = OFFERS.write().unwrap_or_else(PoisonError::into_inner);
   offers.retain(|offer| offer.id != id);
   OFFERED.turn(!offers.is_empty());
}

fn within_limits(offers: &[Offer]) -> bool {
   let Some(newest) = offers.last() else {
      return true;
   };
   let rows = |of: &dyn Fn(&Offer) -> bool| {
      let counted = offers.iter().filter(|offer| of(offer));
      counted.map(|offer| offer.rows.len()).sum::<usize>()
   };
   rows(&|offer| offer.plugin == newest.plugin) <= ROWS_PER_PLUGIN
      && rows(&|_| true) <= ROWS_IN_ALL
      && offers.iter().map(Offer::bytes).sum::<usize>() <= BYTES_IN_ALL
}

fn matching(offers: &[Offer], query: &str) -> Vec<Row> {
   let rows = offers.iter().flat_map(|offer| &offer.rows);
   rows
      .filter(|row| row.key.starts_with(query))
      .take(SHOWN)
      .cloned()
      .collect()
}

unsafe extern "C" fn build(
   out: *mut u8,
   a: Word,
   b: Word,
   c: Word,
   d: Word,
   e: Word,
   f: Word,
   g: Word,
   h: Word,
   i: Word,
   j: Word,
   k: Word,
   l: Word,
   m: Word,
) -> *mut u8 {
   let built = unsafe { (BUILD.function())(out, a, b, c, d, e, f, g, h, i, j, k, l, m) };
   if OFFERED.is_on()
      && !out.is_null()
      && let (Some(layout), Some(heap)) = (LAYOUT.get(), Heap::discord())
      && guarded(|| unsafe { extend(layout, heap, out) }).is_none()
   {
      log::error!("autocomplete: the plugins' rows are not listed");
   }
   built
}

unsafe fn extend(layout: &Autocomplete, heap: Heap, state: *mut u8) {
   let Some(query) = (unsafe { emoji_query(layout, state) }) else {
      return;
   };
   let rows = matching(
      &OFFERS.read().unwrap_or_else(PoisonError::into_inner),
      &query,
   );
   if !rows.is_empty() {
      unsafe { list(layout, heap, state.add(layout.state.items), &rows) };
   }
}

unsafe fn emoji_query(layout: &Autocomplete, state: *const u8) -> Option<String> {
   let number = |at: usize| unsafe { state.add(at).cast::<u32>().read_unaligned() };
   if number(0) == layout.state.none || number(layout.state.trigger) != u32::from(':') {
      return None;
   }
   let held = unsafe { Parts::at(state.add(layout.state.query)) };
   if held.len > held.cap || held.len > LONGEST_QUERY {
      return None;
   }
   let typed = unsafe { text_at(held.start(), held.len) }?;
   let query = typed.strip_prefix(':').unwrap_or(typed);
   (!query.is_empty()).then(|| query.to_lowercase())
}

unsafe fn list(layout: &Autocomplete, heap: Heap, items: *mut u8, rows: &[Row]) {
   let held = unsafe { Parts::at(items) };
   let sound = held.len <= held.cap
      && held.cap <= LONGEST_LIST
      && (held.cap == 0 || held.ptr != 0 && held.ptr.is_multiple_of(ALIGN));
   if !sound || held.len + rows.len() > LONGEST_LIST {
      return;
   }
   let size = layout.item.bytes;
   let Some(mut list) = (unsafe { heap.room(items, rows.len(), size, ALIGN) }) else {
      return;
   };
   for row in rows {
      let Some(name) = heap.text(&row.name) else {
         return;
      };
      let Some(insert) = heap.text(&row.insert) else {
         return unsafe { heap.free_text(name) };
      };
      unsafe {
         let item = list.start().add(list.len * size);
         item.write_bytes(0, size);
         for &absent in &layout.item.optional {
            item.add(absent).cast::<u64>().write_unaligned(u64::MAX);
         }
         name.write(item.add(layout.item.name));
         insert.write(item.add(layout.item.insert));
         list.len += 1;
         list.write(items);
      }
   }
}

#[cfg(test)]
mod tests {
   use phoenix_sigs::locate::autocomplete::{
      ItemLayout,
      StateLayout,
   };

   use super::*;
   use crate::host::tests::{
      full_heap,
      heap,
      open_bytes,
   };

   const ITEM: usize = 0x48;

   fn row(name: &str) -> Row {
      Row {
         key:    name.to_lowercase(),
         name:   name.to_owned(),
         insert: format!("<{name}>"),
      }
   }

   fn offer(plugin: &str, names: &[&str]) -> Offer {
      Offer {
         id:     0,
         plugin: plugin.to_owned(),
         rows:   names.iter().map(|name| row(name)).collect(),
      }
   }

   #[test]
   fn rows_are_found_by_the_start_of_their_name() {
      let offers = [offer("a", &["Wave", "Hello"]), offer("b", &["waves"])];
      let names = |query: &str| {
         let rows = matching(&offers, query);
         rows.into_iter().map(|row| row.name).collect::<Vec<_>>()
      };
      assert_eq!(names("wav"), ["Wave", "waves"]);
      assert_eq!(names("ave"), Vec::<String>::new());
      let many = [offer("a", &["x"; 50])];
      assert_eq!(matching(&many, "x").len(), SHOWN);
   }

   #[test]
   fn one_plugin_cannot_take_all_rows() {
      assert!(within_limits(&[offer("a", &["x"; ROWS_PER_PLUGIN])]));
      let half = ["x"; ROWS_PER_PLUGIN / 2 + 1];
      assert!(!within_limits(&[offer("a", &half), offer("a", &half)]));
      assert!(within_limits(&[offer("a", &half), offer("b", &half)]));
      let long = "x".repeat(BYTES_IN_ALL / 3 + 1);
      assert!(!within_limits(&[offer("a", &[&long])]));
      let full = ["x"; ROWS_PER_PLUGIN];
      let four = ["a", "b", "c", "d"].map(|plugin| offer(plugin, &full));
      assert!(within_limits(&four));
      let [a, b, c, d] = four;
      assert!(!within_limits(&[a, b, c, d, offer("e", &["x"])]));
   }

   #[test]
   fn rows_join_the_list_whole_or_not_at_all() {
      let layout = Autocomplete {
         build: 0,
         state: StateLayout {
            none:    9,
            trigger: 0,
            query:   0,
            items:   0,
         },
         item:  ItemLayout {
            bytes:    ITEM,
            name:     0x10,
            insert:   0x28,
            optional: vec![0, 0x40],
         },
      };
      let mut items = Parts::empty(ALIGN);
      let place = (&raw mut items).cast::<u8>();
      let rows = [row("One"), row("Two")];
      unsafe {
         list(&layout, full_heap(), place, &rows);
         assert_eq!(Parts::at(place), Parts::empty(ALIGN));
         list(&layout, heap(), place, &rows);
         let listed = Parts::at(place);
         assert_eq!((listed.cap, listed.len), (2, 2));
         for (at, row) in rows.iter().enumerate() {
            let item = listed.start().add(at * ITEM);
            assert_eq!(item.cast::<u64>().read(), u64::MAX);
            assert_eq!(item.add(8).cast::<u64>().read(), 0);
            let (name, insert) = (Parts::at(item.add(0x10)), Parts::at(item.add(0x28)));
            assert_eq!(text_at(name.start(), name.len), Some(row.name.as_str()));
            assert_eq!(
               text_at(insert.start(), insert.len),
               Some(row.insert.as_str())
            );
            heap().free_text(name);
            heap().free_text(insert);
         }
         heap().free(listed.start(), 2 * ITEM, ALIGN);
      }
      assert_eq!(open_bytes(), 0);
      let mut broken = Parts {
         cap: 1,
         ptr: 8,
         len: 2,
      };
      unsafe { list(&layout, heap(), (&raw mut broken).cast(), &rows) };
      assert_eq!((broken.cap, broken.len), (1, 2));
   }
}
