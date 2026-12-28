use std::{
   ffi::c_void,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::menu::ItemMenu;

use super::{
   entries::{
      Click,
      Entry,
      Target,
      inline_rows,
      shown_on,
   },
   native::{
      CLICKED,
      CLICKS,
      Item,
      Mark,
      PushFn,
   },
};
use crate::{
   detour::{
      Original,
      function_at,
   },
   gpui::alloc_rc_u64,
   host::{
      Parts,
      text_at,
   },
};

type Text = [u64; 3];
type TextFn = unsafe extern "C" fn(*mut Text, *const u8, usize) -> *mut Text;
type ItemFn = unsafe extern "C" fn(*mut Item, *const u8, usize, *const Text) -> *mut Item;
type Picked = [usize; 3];
type PickFn = unsafe extern "C" fn(
   *mut Picked,
   *const c_void,
   *const u8,
   usize,
   u64,
   u64,
   u64,
   u64,
) -> *mut Picked;

const ACTION: &str = "sb-";
const SUBMENU: &str = "sm-";

pub(super) struct Plain {
   pub(super) push: PushFn,
   new:             ItemFn,
   text:            TextFn,
}

impl Plain {
   pub(super) const fn new(menu: &ItemMenu) -> Self {
      Self {
         push: function_at(menu.add),
         new:  function_at(menu.make),
         text: function_at(menu.label),
      }
   }

   fn row(&self, id: &str, label: &str) -> Item {
      let mut text: Text = [0; 3];
      unsafe { (self.text)(&raw mut text, label.as_ptr(), label.len()) };
      Item::built(|out| unsafe { (self.new)(out, id.as_ptr(), id.len(), &raw const text) })
   }

   pub(super) unsafe fn push_action(
      &self,
      list: *mut Parts,
      entry: &Entry,
      target: Target,
      mark_at: Option<usize>,
   ) {
      let token = CLICKS.add_once(Click::on(entry, target));
      let mut item = self.row(&format!("{ACTION}{token}"), &entry.look.label);
      if let (Some(at), Some(mark)) = (mark_at, Mark::of(&entry.look)) {
         item.put(at, [mark.kind, mark.on.into()]);
      }
      unsafe { (self.push)(list, &raw mut item) };
   }

   pub(super) unsafe fn push_submenu(&self, list: *mut Parts, entry: &Entry, flag_at: usize) {
      let mut item = self.row(&format!("{SUBMENU}{}", entry.id), &entry.look.label);
      item.put(flag_at, 1_u8);
      unsafe { (self.push)(list, &raw mut item) };
   }

   pub(super) unsafe fn add(&self, list: *mut Parts, target: Target) {
      let rows = shown_on(target).into_iter().flat_map(|shown| {
         if shown.children.is_empty() {
            vec![shown.entry]
         } else {
            inline_rows(shown, target)
         }
      });
      let rows: Vec<Entry> = rows.collect();
      for entry in &rows {
         unsafe { self.push_action(list, entry, target, None) };
      }
   }
}

fn number_of(kind: &str, id: &str) -> Option<u64> {
   let is_short = id.len() < size_of::<Text>();
   let number = id.strip_prefix(kind).filter(|_| is_short)?;
   number.parse().ok()
}

pub(super) unsafe fn opened_submenu(id: *const u8, len: usize) -> Option<u64> {
   if len >= size_of::<Text>() {
      return None;
   }
   number_of(SUBMENU, unsafe { text_at(id, len) }?)
}

pub(super) struct Picks {
   original: Original<PickFn>,
   tag:      OnceLock<u64>,
}

pub(super) const SERVERS: usize = 0;
pub(super) const FOLDERS: usize = 1;

static PICKS: [Picks; 2] = [const {
   Picks {
      original: Original::new(),
      tag:      OnceLock::new(),
   }
}; 2];

pub(super) fn answer_picks<const MENU: usize>(
   image: &Image<'static>,
   at: usize,
   action_tag: u64,
) -> bool {
   let picks = &PICKS[MENU];
   if picks.original.is_hooked() {
      return true;
   }
   picks.tag.get_or_init(|| action_tag);
   let what = "desktop context menu: menu click hook failed";
   unsafe { picks.original.at_entry(image, at, picked::<MENU>, what) }
}

unsafe fn own_token(id: *const u8) -> Option<u64> {
   let len = usize::from(unsafe { *id.as_ref()? });
   if len >= size_of::<Text>() {
      return None;
   }
   let token = number_of(ACTION, unsafe { text_at(id.wrapping_add(1), len) }?)?;
   CLICKS.get(token).map(|_| token)
}

unsafe extern "C" fn picked<const MENU: usize>(
   out: *mut Picked,
   handler: *const c_void,
   id: *const u8,
   extra: usize,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut Picked {
   let picks = &PICKS[MENU];
   let held = unsafe { own_token(id) }.and_then(alloc_rc_u64);
   if let (Some(held), Some(tag)) = (held, picks.tag.get()) {
      let table = &raw const CLICKED;
      let words = [
         usize::try_from(*tag).unwrap_or_default(),
         held.expose_provenance(),
         table.expose_provenance(),
      ];
      unsafe { out.write(words) };
      return out;
   }
   unsafe { picks.original.function()(out, handler, id, extra, s0, s1, s2, s3) }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_our_own_short_ids_are_read() {
      assert_eq!(number_of(ACTION, "sb-12"), Some(12));
      assert_eq!(number_of(SUBMENU, "sm-281474976710656"), Some(1 << 48));
      for id in [
         "",
         "sb-",
         "sb-x",
         "sm-12",
         "leave-server",
         "sb-000000000000000000001",
      ] {
         assert_eq!(number_of(ACTION, id), None, "{id}");
      }
   }

   #[test]
   fn an_opened_submenu_is_told_by_its_text() {
      let id = "sm-77";
      unsafe {
         assert_eq!(opened_submenu(id.as_ptr(), id.len()), Some(77));
         assert_eq!(opened_submenu(std::ptr::null(), 4), None);
         assert_eq!(opened_submenu(id.as_ptr(), 24), None);
         assert_eq!(own_token(std::ptr::null()), None);
         assert_eq!(own_token(b"\x05sb-9\0".as_ptr()), None);
         assert_eq!(own_token(b"\x20".as_ptr()), None);
      }
   }
}
