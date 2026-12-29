use std::{
   ffi::c_void,
   ptr,
   slice,
   sync::OnceLock,
};

use phoenix_sigs::{
   layout,
   locate::menu::{
      MenuLayout,
      MessageMenu,
      SubmenuLayout,
   },
};

use super::{
   entries::{
      Click,
      Entry,
      Look,
      Target,
      Tokens,
      inline_rows,
      shown_on,
      submenu_rows,
   },
   icons::map_icon,
};
use crate::{
   X86_CODE,
   detour::{
      function_at,
      guarded,
      sret_wrap,
   },
   gpui::{
      ClosureTable,
      RcInner,
      Scratch,
      TextRef,
      alloc_rc_u64,
      intern_str,
      pinned_rc_u64,
   },
   host::{
      Parts,
      WORD,
   },
   located::{
      LazyMap,
      SUBMENU,
   },
};

pub(super) type Item = Scratch<{ layout::SCRATCH_BYTES }>;

type PropsFn = unsafe extern "C" fn(*mut u8, *const TextRef, u8, u8) -> *mut u8;
type IdFn = unsafe extern "C" fn(*mut Item, *mut Item, *const u8, usize) -> *mut Item;
type IconFn = unsafe extern "C" fn(*mut Item, *mut Item, u16) -> *mut Item;
type ColorFn = unsafe extern "C" fn(*mut Item, *mut Item, u8) -> *mut Item;
pub(super) type PushFn = unsafe extern "C" fn(*mut Parts, *mut Item);

const RED: u8 = 2;
const RC_HEAD: usize = 2 * WORD;

pub(super) struct Menu {
   props:     PropsFn,
   id:        IdFn,
   icon:      IconFn,
   color:     Option<ColorFn>,
   push:      PushFn,
   separator: Option<u64>,
   submenu:   Option<SubmenuLayout>,
   id_at:     Option<usize>,
   pub at:    MenuLayout,
}

static MENU: OnceLock<Menu> = OnceLock::new();

pub(super) static CLICKS: Tokens<Click> = Tokens::new();
pub(super) static CLICKED: ClosureTable = ClosureTable::for_u64(clicked as *const c_void);

static SUBMENUS: Tokens<(u64, Target)> = Tokens::new();
static OPENED: OnceLock<ClosureTable> = OnceLock::new();

pub(super) fn menu() -> Option<&'static Menu> {
   MENU.get()
}

pub(super) fn found(ix: &LazyMap<'_>, menu: &MessageMenu) -> Result<(), &'static str> {
   let mut menu = Menu {
      props:     function_at(sret_wrap(menu.calls.make)?),
      id:        function_at(sret_wrap(menu.calls.id)?),
      icon:      function_at(sret_wrap(menu.calls.icon)?),
      color:     menu
         .calls
         .color
         .and_then(|color| sret_wrap(color).ok())
         .map(function_at),
      push:      function_at(menu.calls.add),
      separator: if X86_CODE {
         Some(layout::SEPARATOR_TAG)
      } else {
         menu.divider
      },
      submenu:   submenu(ix),
      id_at:     None,
      at:        menu.item,
   };
   menu.id_at = menu.find_id();
   MENU.get_or_init(|| menu);
   Ok(())
}

fn submenu(ix: &LazyMap<'_>) -> Option<SubmenuLayout> {
   let found = SUBMENU.get(ix);
   let found = found
      .inspect_err(|err| log::warn!("desktop context menu: {err}, submenus show inline"))
      .ok()?;
   let mut opened = submenu_opened as *const () as usize;
   if !X86_CODE {
      let Some(callee) = phoenix_hook::image::sret_callee(opened) else {
         log::warn!("desktop context menu: no memory for the submenu thunk, submenus show inline");
         return None;
      };
      opened = callee;
   }
   OPENED.get_or_init(|| ClosureTable::for_u64(ptr::with_exposed_provenance(opened)));
   Some(found)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Mark {
   pub(super) kind: u8,
   pub(super) on:   bool,
}

impl Mark {
   const CHECK: u8 = 1;
   const RADIO: u8 = 2;

   pub(super) fn of(look: &Look) -> Option<Self> {
      let (kind, on) = match look.icon.as_deref()? {
         "velacord:check-on" => (Self::CHECK, true),
         "velacord:check-off" => (Self::CHECK, false),
         "velacord:radio-on" => (Self::RADIO, true),
         "velacord:radio-off" => (Self::RADIO, false),
         _ => return None,
      };
      Some(Self { kind, on })
   }
}

fn held_token(token: u64) -> Option<*mut RcInner> {
   let pinned = || (!X86_CODE).then(|| pinned_rc_u64(token));
   alloc_rc_u64(token).or_else(pinned)
}

fn tagged(tag: u64) -> Item {
   let mut item = Item::zeroed();
   item.put(0, tag);
   item
}

pub(super) unsafe fn push_separator(push: PushFn, list: *mut Parts, tag: Option<u64>) {
   if let Some(tag) = tag.filter(|_| unsafe { (*list).len } > 0) {
      let mut separator = tagged(tag);
      unsafe { push(list, &raw mut separator) };
   }
}

impl Menu {
   fn with_id(&self, mut item: Item, id: &str) -> Item {
      Item::built(|out| unsafe { (self.id)(out, &raw mut item, id.as_ptr(), id.len()) })
   }

   fn find_id(&self) -> Option<usize> {
      let named = self.with_id(tagged(self.at.action), "zq");
      let bytes = named.bytes().get(..self.at.bytes)?;
      bytes.windows(3).position(|bytes| bytes == b"\x02zq")
   }

   fn finished(&self, mut item: Item, props: usize, entry: &Entry) -> Item {
      let look = &entry.look;
      let mark = Mark::of(look);
      let (kind, on) = mark.map_or((0, false), |mark| (mark.kind, mark.on));
      let label = TextRef::from_str(&look.label);
      unsafe {
         (self.props)(
            item.as_mut_ptr().add(props),
            &raw const label,
            kind,
            on.into(),
         )
      };
      let id = intern_str(&format!("velacord-msg-action-{}", entry.id));
      let mut item = self.with_id(item, id);
      let has_icon = mark.is_none() && (look.icon.is_some() || entry.parent.is_none());
      let icon = has_icon.then(|| map_icon(look.icon.as_deref())).flatten();
      if let Some(icon) = icon {
         item = Item::built(|out| unsafe { (self.icon)(out, &raw mut item, icon) });
      }
      if let Some(color) = self.color.filter(|_| look.danger) {
         item = Item::built(|out| unsafe { color(out, &raw mut item, RED) });
      }
      item
   }

   fn row(&self, entry: &Entry, target: Target) -> Option<Item> {
      let held = held_token(CLICKS.add(Click::on(entry, target)))?;
      let at = &self.at;
      let mut item = tagged(at.action);
      item.put(at.click.kind, 0_u64);
      item.put(at.click.at, held);
      item.put(at.click.at + WORD, &raw const CLICKED);
      Some(self.finished(item, at.entry.at, entry))
   }

   fn submenu_row(&self, entry: &Entry, target: Target) -> Option<Item> {
      let submenu = self.submenu?;
      let same_size = submenu.entry.bytes == self.at.entry.bytes;
      let opened = OPENED.get().filter(|_| same_size)?;
      let held = held_token(SUBMENUS.add((entry.id, target)))?;
      let mut item = tagged(submenu.tag);
      item.put(submenu.open, held);
      item.put(submenu.open + WORD, ptr::from_ref(opened));
      item.put(submenu.mode.at, submenu.mode.value);
      Some(self.finished(item, submenu.entry.at, entry))
   }

   unsafe fn push(&self, list: *mut Parts, item: Option<Item>) {
      if let Some(mut item) = item {
         unsafe { (self.push)(list, &raw mut item) };
      }
   }

   unsafe fn add(&self, list: *mut Parts, target: Target) {
      let shown = shown_on(target);
      if shown.is_empty() {
         return;
      }
      unsafe { push_separator(self.push, list, self.separator) };
      for shown in shown {
         let row = if shown.children.is_empty() {
            self.row(&shown.entry, target)
         } else if let Some(submenu) = self.submenu_row(&shown.entry, target) {
            Some(submenu)
         } else {
            for child in inline_rows(shown, target) {
               unsafe { self.push(list, self.row(&child, target)) };
            }
            continue;
         };
         unsafe { self.push(list, row) };
      }
   }

   pub(super) unsafe fn press(
      &self,
      list: *mut Parts,
      id: &str,
      window: *mut c_void,
      mut app: *mut c_void,
   ) -> bool {
      type PressFn = unsafe extern "C" fn(*const u8, *const u8, *mut c_void, *mut c_void);
      let (Some(id_at), Ok(len)) = (self.id_at, u8::try_from(id.len())) else {
         return false;
      };
      let is_wanted = |item: &&[u8]| {
         let held = item.get(id_at..).and_then(<[u8]>::split_first);
         held.is_some_and(|(held, text)| *held == len && text.starts_with(id.as_bytes()))
      };
      let Some(item) = unsafe { items(list, self.at.bytes) }.find(is_wanted) else {
         log::warn!("double click: the menu has no {id:?}");
         return false;
      };
      let is_direct = word(item, self.at.click.kind) == 0;
      let Some(held) = self.held(item).filter(|_| is_direct) else {
         return false;
      };
      let Some(ClosureTable { align, call, .. }) = (unsafe { held.table() }) else {
         return false;
      };
      let value = held
         .rc
         .wrapping_add(RC_HEAD.next_multiple_of((*align).max(1)));
      unsafe {
         function_at::<PressFn>(call.expose_provenance())(
            value,
            ptr::null(),
            window,
            (&raw mut app).cast(),
         );
         (*list).len = 0;
      }
      true
   }

   pub(super) fn held(&self, item: &[u8]) -> Option<Held> {
      let at = &self.at;
      let rc = ptr::with_exposed_provenance::<u8>(word(item, at.click.at));
      let table = ptr::with_exposed_provenance::<ClosureTable>(word(item, at.click.at + WORD));
      let is_action = word(item, 0) as u64 == at.action;
      (is_action && !rc.is_null()).then_some(Held { rc, table })
   }
}

pub(super) struct Held {
   rc:    *const u8,
   table: *const ClosureTable,
}

impl Held {
   pub(super) const unsafe fn captured<T: Copy>(&self) -> T {
      unsafe { self.rc.add(RC_HEAD).cast::<T>().read_unaligned() }
   }

   pub(super) unsafe fn table(&self) -> Option<&'static ClosureTable> {
      unsafe { self.table.as_ref() }.filter(|_| self.table.is_aligned())
   }
}

fn word(item: &[u8], at: usize) -> usize {
   let bytes = item.get(at..).and_then(<[u8]>::first_chunk);
   bytes.map_or(0, |bytes| usize::from_ne_bytes(*bytes))
}

pub(super) unsafe fn items<'a>(list: *const Parts, size: usize) -> impl Iterator<Item = &'a [u8]> {
   let Parts { ptr, len, .. } = unsafe { list.read() };
   let bytes = len.checked_mul(size).filter(|bytes| *bytes > 0 && ptr != 0);
   let bytes = bytes.map(|bytes| unsafe {
      slice::from_raw_parts(ptr::with_exposed_provenance::<u8>(ptr), bytes)
   });
   bytes.unwrap_or_default().chunks_exact(size.max(1))
}

pub(super) unsafe fn add_rows(list: *mut Parts, target: Target) {
   if let Some(menu) = menu().filter(|_| !list.is_null()) {
      guarded(|| unsafe { menu.add(list, target) });
   }
}

unsafe extern "C" fn clicked(
   token: *const u64,
   _event: *const c_void,
   _window: *mut c_void,
   _app: *mut c_void,
) {
   guarded(|| {
      if token.is_null() {
         return;
      }
      if let Some(click) = CLICKS.get(unsafe { token.read_unaligned() }) {
         click.send();
      }
   });
}

unsafe extern "C" fn submenu_opened(out: *mut Parts, token: *const u64) -> *mut Parts {
   if out.is_null() {
      return out;
   }
   unsafe { out.write(Parts::empty(WORD)) };
   guarded(|| {
      let Some(menu) = menu().filter(|_| !token.is_null()) else {
         return;
      };
      let Some((parent, target)) = SUBMENUS.get(unsafe { token.read_unaligned() }) else {
         return;
      };
      for entry in submenu_rows(parent, target) {
         unsafe { menu.push(out, menu.row(&entry, target)) };
      }
   });
   out
}

#[cfg(test)]
mod tests {
   use super::*;

   fn mark(icon: Option<&str>) -> Option<(u8, bool)> {
      let look = Look {
         label:  "Row".to_owned(),
         icon:   icon.map(str::to_owned),
         danger: false,
      };
      Mark::of(&look).map(|mark| (mark.kind, mark.on))
   }

   #[test]
   fn only_our_marks_draw_a_box_or_a_dot() {
      assert_eq!(mark(Some("velacord:check-on")), Some((1, true)));
      assert_eq!(mark(Some("velacord:check-off")), Some((1, false)));
      assert_eq!(mark(Some("velacord:radio-on")), Some((2, true)));
      assert_eq!(mark(Some("velacord:radio-off")), Some((2, false)));
      assert_eq!(mark(Some("Trash")), None);
      assert_eq!(mark(None), None);
   }

   #[test]
   fn a_list_gives_its_items() {
      let held = [1_u8, 2, 3, 4, 5, 6];
      let list = |len| {
         Parts {
            cap: 3,
            ptr: held.as_ptr().expose_provenance(),
            len,
         }
      };
      let given = |list: Parts, size| unsafe { items(&raw const list, size) }.collect::<Vec<_>>();
      assert_eq!(given(list(3), 2), [[1, 2], [3, 4], [5, 6]]);
      assert!(given(list(0), 2).is_empty());
      assert!(given(list(3), 0).is_empty());
      assert!(given(list(usize::MAX), 2).is_empty());
      assert!(given(Parts::empty(WORD), 2).is_empty());
   }

   #[test]
   fn a_word_outside_the_item_is_zero() {
      let item = 7_usize.to_ne_bytes();
      assert_eq!([0, 1, 9].map(|at| word(&item, at)), [7, 0, 0]);
   }
}
