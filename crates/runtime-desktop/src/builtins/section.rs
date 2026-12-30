use std::ptr;

use phoenix_sigs::locate::commands::CommandSections;

use super::options::NOTHING;
use crate::host::{
   Heap,
   Parts,
   WORD,
   nth_word,
   put_word,
};

pub const NAME: &str = "Velacord";
const APP: usize = 1;
const BEFORE_ITEMS: usize = 2 * WORD;

pub struct Sections<'a> {
   pub shape:        &'a CommandSections,
   pub command_size: usize,
   pub heap:         Heap,
}

impl Sections<'_> {
   pub unsafe fn split_off(&self, list: *mut u8, ours: impl Fn(*const u8) -> bool) -> bool {
      let Self {
         shape,
         command_size,
         heap,
      } = *self;
      let size = shape.section.size;
      let Some(held) = Parts::peek(list.expose_provenance()) else {
         return false;
      };
      let is_builtin =
         |&at: &usize| unsafe { nth_word(held.start().add(at * size), 0) } as u64 == shape.tag.builtin;
      let Some(at) = (0..held.len).find(is_builtin) else {
         return true;
      };
      unsafe {
         let place = held.start().add(at * size + shape.section.commands_at);
         let Some(commands) = Parts::peek(place.expose_provenance()) else {
            return false;
         };
         if nth_word(place, 3 * WORD) != NOTHING {
            return false;
         }
         let command = |index: usize| commands.start().add(index * command_size);
         let (ours, theirs): (Vec<_>, Vec<_>) =
            (0..commands.len).partition(|&index| ours(command(index)));
         if ours.is_empty() {
            return true;
         }
         let Some(name) = heap.text(NAME) else {
            return false;
         };
         let bytes = ours.len() * command_size;
         let Some(moved) = heap.block(bytes, WORD) else {
            heap.free_text(name);
            return false;
         };
         let Some(grown) = heap.room(list, 1, size, WORD) else {
            heap.free(moved, bytes, WORD);
            heap.free_text(name);
            return false;
         };
         for (to, &from) in ours.iter().enumerate() {
            ptr::copy_nonoverlapping(command(from), moved.add(to * command_size), command_size);
         }
         for (to, &from) in theirs.iter().enumerate() {
            ptr::copy(command(from), command(to), command_size);
         }
         let builtin = grown.start().add(at * size);
         let own = builtin.add(size);
         ptr::copy(own, own.add(size), (held.len - at - 1) * size);
         ptr::copy_nonoverlapping(builtin, own, size);
         put_word(builtin, shape.section.commands_at + 2 * WORD, theirs.len());
         own.cast::<u64>().write_unaligned(shape.tag.app);
         put_word(own, shape.section.app_id_at, APP);
         name.write(own.add(shape.section.name_at));
         let listed = Parts {
            cap: ours.len(),
            ptr: moved.expose_provenance(),
            len: ours.len(),
         };
         listed.write(own.add(shape.section.commands_at));
         put_word(list, 2 * WORD, held.len + 1);
      }
      true
   }

   pub unsafe fn label(
      &self,
      shared: *mut u8,
      count: usize,
      ours: impl Fn(*const u8) -> bool,
   ) -> bool {
      (0..count).all(|at| unsafe {
         let item = shared.add(BEFORE_ITEMS + at * self.shape.bytes_per_item);
         let label = item.add(self.command_size);
         !ours(item)
            || Parts::peek(label.expose_provenance()).is_none()
            || self.heap.replace_text(label, NAME)
      })
   }
}

#[cfg(test)]
mod tests {
   use phoenix_sigs::locate::commands::{
      SectionRecord,
      SectionTags,
   };

   use super::*;
   use crate::host::{
      glance_at_text,
      tests::{
         full_heap,
         heap,
         open_bytes,
      },
   };

   const COMMAND: usize = 2;
   const SECTION: usize = 10;
   const COMMANDS: usize = 5;
   const BUILTIN: usize = 7;
   const APP_KIND: usize = 9;

   const SHAPE: CommandSections = CommandSections {
      browse:         phoenix_sigs::locate::commands::Callee {
         at:     0,
         out_x8: false,
      },
      typed:          0,
      bytes_per_item: (COMMAND + 4) * WORD,
      section:        SectionRecord {
         size:        SECTION * WORD,
         app_id_at:   WORD,
         name_at:     2 * WORD,
         commands_at: COMMANDS * WORD,
      },
      tag:            SectionTags {
         builtin: BUILTIN as u64,
         app:     APP_KIND as u64,
      },
   };

   const fn sections(heap: Heap) -> Sections<'static> {
      Sections {
         shape: &SHAPE,
         command_size: COMMAND * WORD,
         heap,
      }
   }

   fn is_ours(command: *const u8) -> bool {
      unsafe { nth_word(command, 0) >= 100 }
   }

   fn section(tag: usize, commands: Parts) -> [usize; SECTION] {
      let Parts { cap, ptr, len } = commands;
      [tag, 0, 0, 1, 0, cap, ptr, len, NOTHING, tag * 11]
   }

   fn commands(ids: &[usize]) -> Parts {
      let records = Vec::from_iter(ids.iter().map(|&id| [id, id + 1]));
      heap().copy(&records).unwrap()
   }

   fn ids(section: &[usize; SECTION]) -> Vec<usize> {
      let [cap, ptr, len] = section[COMMANDS..][..3].try_into().unwrap();
      let list = Parts { cap, ptr, len };
      let records =
         unsafe { std::slice::from_raw_parts(list.start().cast::<[usize; COMMAND]>(), list.len) };
      assert!(records.iter().all(|[id, next]| id + 1 == *next));
      records.iter().map(|[id, _]| *id).collect()
   }

   fn place(list: &mut Parts) -> *mut u8 {
      (&raw mut *list).cast()
   }

   unsafe fn free_commands(section: &[usize; SECTION]) {
      let block = ptr::with_exposed_provenance_mut(section[COMMANDS + 1]);
      unsafe { heap().free(block, section[COMMANDS] * COMMAND * WORD, WORD) };
   }

   #[test]
   fn our_commands_move_to_their_own_section() {
      let builtin = commands(&[1, 100, 2, 101, 3]);
      let records = [
         section(1, Parts::empty(WORD)),
         section(BUILTIN, builtin),
         section(2, Parts::empty(WORD)),
      ];
      let mut list = heap().copy(&records).unwrap();
      assert!(unsafe { sections(heap()).split_off(place(&mut list), is_ours) });
      assert_eq!((list.cap, list.len), (4, 4));
      let now = unsafe { list.start().cast::<[[usize; SECTION]; 4]>().read() };
      assert_eq!(now[0], records[0]);
      assert_eq!(now[3], records[2]);
      assert_eq!(ids(&now[1]), [1, 2, 3]);
      assert_eq!(now[1][COMMANDS], 5);
      assert_eq!(ids(&now[2]), [100, 101]);
      assert_eq!(now[2][..2], [APP_KIND, APP]);
      assert_eq!(now[2][8..], [NOTHING, BUILTIN * 11]);
      let name = now[2][2..].as_ptr().expose_provenance();
      assert_eq!(glance_at_text(name, 32).as_deref(), Some(NAME));
      unsafe {
         assert!(sections(heap()).split_off(place(&mut list), is_ours));
         assert_eq!(list.len, 4);
         free_commands(&now[1]);
         free_commands(&now[2]);
         heap().free_text(Parts::at(now[2][2..].as_ptr().cast()));
         heap().free(list.start(), 4 * SECTION * WORD, WORD);
      }
      assert_eq!(open_bytes(), 0);
   }

   #[test]
   fn without_memory_nothing_changes() {
      let builtin = commands(&[1, 100]);
      let records = [section(BUILTIN, builtin)];
      let mut list = heap().copy(&records).unwrap();
      let before = list;
      assert!(!unsafe { sections(full_heap()).split_off(place(&mut list), is_ours) });
      assert_eq!(list, before);
      let now = unsafe { list.start().cast::<[usize; SECTION]>().read() };
      assert_eq!(now, records[0]);
      assert_eq!(ids(&now), [1, 100]);
      unsafe {
         free_commands(&now);
         heap().free(list.start(), SECTION * WORD, WORD);
      }
      assert_eq!(open_bytes(), 0);
   }

   #[test]
   fn an_unknown_section_layout_is_left_alone() {
      let builtin = commands(&[100]);
      let mut records = [section(BUILTIN, builtin)];
      records[0][COMMANDS + 3] = 0;
      let mut list = heap().copy(&records).unwrap();
      assert!(!unsafe { sections(heap()).split_off(place(&mut list), is_ours) });
      assert_eq!(list.len, 1);
      unsafe {
         free_commands(&records[0]);
         heap().free(list.start(), SECTION * WORD, WORD);
      }
      let mut nothing = Parts::empty(WORD);
      assert!(unsafe { sections(heap()).split_off(place(&mut nothing), is_ours) });
      assert_eq!(open_bytes(), 0);
   }

   #[test]
   fn typed_commands_name_their_section() {
      let label = heap().text("Built-In").unwrap();
      let item = |id: usize, label: Parts| [id, 0, label.cap, label.ptr, label.len, 0];
      let mut shared = vec![1, 1];
      shared.extend(item(5, label));
      shared.extend(item(100, heap().text("Built-In").unwrap()));
      let items = shared.as_mut_ptr().cast::<u8>();
      assert!(unsafe { sections(heap()).label(items, 2, is_ours) });
      let label = |at: usize| {
         let label = shared[2 + at * (COMMAND + 4) + COMMAND..].as_ptr();
         (glance_at_text(label.expose_provenance(), 32), unsafe {
            Parts::at(label.cast())
         })
      };
      let (first, theirs) = label(0);
      let (second, ours) = label(1);
      assert_eq!(first.as_deref(), Some("Built-In"));
      assert_eq!(second.as_deref(), Some(NAME));
      unsafe {
         heap().free_text(theirs);
         heap().free_text(ours);
      }
      assert_eq!(open_bytes(), 0);
   }
}
