use std::{
   ops::Range,
   ptr,
   sync::OnceLock,
};

use phoenix_hook::image::Image;

use crate::gpui::{
   self,
   BareBox,
   RawElement,
};

const WORD: usize = size_of::<usize>();

#[derive(Clone, Copy)]
struct Shape {
   table: usize,
   at:    usize,
}

static TABLES: OnceLock<Vec<Range<usize>>> = OnceLock::new();

pub fn install(image: &Image<'static>) {
   let constant = image
      .segments
      .iter()
      .filter(|segment| !segment.holds_code && !segment.writable);
   TABLES.get_or_init(|| {
      constant
         .map(|segment| segment.addr..segment.end())
         .collect()
   });
}

unsafe fn word(at: usize) -> usize {
   unsafe { ptr::with_exposed_provenance::<usize>(at).read() }
}

fn halves(element: *const RawElement) -> [usize; 2] {
   const DATA: usize = 1;
   const TABLE: usize = 2;

   let words = element.cast::<usize>();
   [DATA, TABLE].map(|at| unsafe { words.add(at).read_unaligned() })
}

fn place_in(bytes: &[u8], div: &[u8]) -> Option<usize> {
   let last = bytes.len().checked_sub(div.len())?;
   (0..=last / WORD)
      .rev()
      .map(|words| words * WORD)
      .find(|&at| bytes[at..at + div.len()] == *div)
}

fn learn() -> Option<Shape> {
   const TABLE_WORDS: usize = 3;
   const MOST_BYTES: usize = 0x1000;

   let div = gpui::bare_box()?;
   let before = div.bytes()[..gpui::layout()?.div.bytes].to_vec();
   let made = gpui::box_as_any(div)?;
   let [data, table] = halves(&raw const made);
   let is_table = |known: &Range<usize>| {
      known.contains(&table) && known.contains(&(table + TABLE_WORDS * WORD))
   };
   if data == 0
      || !data.is_multiple_of(WORD)
      || !table.is_multiple_of(WORD)
      || !TABLES.get()?.iter().any(is_table)
   {
      return None;
   }
   let [size, align] = [1, 2].map(|at| unsafe { word(table + at * WORD) });
   if size > MOST_BYTES || align != WORD {
      return None;
   }
   let bytes =
      unsafe { std::slice::from_raw_parts(ptr::with_exposed_provenance::<u8>(data), size) };
   place_in(bytes, &before).map(|at| Shape { table, at })
}

fn shape() -> Option<Shape> {
   static SHAPE: OnceLock<Option<Shape>> = OnceLock::new();
   *SHAPE.get_or_init(|| {
      let shape = learn();
      if shape.is_none() {
         log::warn!(
            "native div: this Discord packs its elements differently, they stay as they are"
         );
      }
      shape
   })
}

pub unsafe fn div_in(element: *const RawElement) -> Option<*mut BareBox> {
   let shape = shape()?;
   let [data, table] = halves(element);
   (table == shape.table && data != 0).then(|| ptr::with_exposed_provenance_mut(data + shape.at))
}

pub unsafe fn first_child(div: *mut BareBox) -> Option<*mut RawElement> {
   const MOST_CHILDREN: usize = 64;

   let layout = &gpui::layout()?.div;
   let children = unsafe { div.cast::<u8>().add(layout.children) };
   let room = (layout.bytes - layout.children - WORD) / size_of::<RawElement>();
   let held = unsafe {
      children
         .add(room * size_of::<RawElement>())
         .cast::<usize>()
         .read()
   };
   let (first, count) = if held > room {
      unsafe {
         (
            children.cast::<*mut u8>().read(),
            children.add(WORD).cast::<usize>().read(),
         )
      }
   } else {
      (children, held)
   };
   (!first.is_null() && (1..=MOST_CHILDREN).contains(&count)).then(|| first.cast())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_div_is_found_behind_what_is_stored_before_it() {
      let div = [7u8, 0, 0, 0, 0, 0, 0, 1, 9, 9, 9, 9, 0, 0, 0, 0];
      let mut bytes = vec![0u8; 48];
      bytes[..16].copy_from_slice(&div);
      bytes[32..].copy_from_slice(&div);
      assert_eq!(place_in(&bytes, &div), Some(32));
      bytes[47] = 1;
      assert_eq!(place_in(&bytes, &div), Some(0));
      bytes[0] = 0;
      assert_eq!(place_in(&bytes, &div), None);
      assert_eq!(place_in(&div[..8], &div), None);
   }
}
