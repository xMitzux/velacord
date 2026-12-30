use std::{
   cell::Cell,
   ffi::c_void,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_runtime::WhereInMenu;
use phoenix_sigs::locate::{
   folder_menu::FolderMenu,
   role_menu::role_menu,
   stream_menu::{
      QualityMenu,
      StartMenu,
   },
};

use super::{
   entries::{
      Target,
      entries_for,
      is_used,
      rows_below,
   },
   native::{
      Menu,
      append_rows,
      items,
      menu,
      push_separator,
   },
   plain::{
      FOLDERS,
      Plain,
      answer_picks,
      opened_submenu,
   },
   targets,
};
use crate::{
   detour::{
      Original,
      guarded,
   },
   host::{
      Parts,
      WORD,
      words_at,
   },
   located::{
      FOLDER_MENU,
      LazyMap,
      OrWarn as _,
      STREAM_MENUS,
      get,
   },
   stream,
};

type QualityCall = unsafe extern "C" fn(*mut Parts, *mut c_void) -> *mut Parts;
type WatchedCall = unsafe extern "C" fn(*mut Parts, usize, usize, usize) -> *mut Parts;
type StartCall = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
type BoxCall = unsafe extern "C" fn(*mut Parts) -> *mut c_void;
type FolderCall = unsafe extern "C" fn(*mut Parts, usize, usize, usize, usize, usize) -> *mut Parts;
type OpenCall = unsafe extern "C" fn(*mut Parts, usize, usize, *const u8, usize) -> *mut Parts;
type RoleCall = unsafe extern "C" fn(usize, usize, f32, f32, *mut Parts, usize) -> usize;

static QUALITY: Original<QualityCall> = Original::new();
static CHECKED: OnceLock<usize> = OnceLock::new();
static WATCHED: Original<WatchedCall> = Original::new();
static START: Original<StartCall> = Original::new();
static BOXED: Original<BoxCall> = Original::new();
static FOLDER: Original<FolderCall> = Original::new();
static FOLDER_MENU_UP: Original<OpenCall> = Original::new();
static FOLDERS_AT: OnceLock<(FolderMenu, Plain)> = OnceLock::new();
static ROLE: Original<RoleCall> = Original::new();

thread_local! {
   static STARTING: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn is_hooked(place: WhereInMenu) -> bool {
   match place {
      WhereInMenu::StreamQuality => QUALITY.is_hooked() || START.is_hooked(),
      WhereInMenu::WatchedStream => WATCHED.is_hooked(),
      WhereInMenu::Folder => FOLDER.is_hooked(),
      WhereInMenu::Role => ROLE.is_hooked(),
      _ => false,
   }
}

fn hooked(what: &str, at: usize) {
   log::info!("menus: following {what} at {at:#x}");
}

pub(super) fn install_streams(image: &Image<'static>, ix: &LazyMap<'_>) {
   let Some(menus) = STREAM_MENUS.get(ix).or_warn("menus", "no rows on streams") else {
      return;
   };
   match &menus.quality {
      Ok(menu) => install_quality(image, menu),
      Err(err) => log::warn!("menus: nothing on stream quality: {err}"),
   }
   match menus.watched {
      Ok(at) => {
         let what = "menus: can't follow watched streams";
         if unsafe { WATCHED.at_builder(image, at, watched_built, what) } {
            hooked("the menu of watched streams", at);
         }
      },
      Err(err) => log::warn!("menus: nothing on watched streams: {err}"),
   }
   match &menus.start {
      Ok(menu) => install_start(image, menu),
      Err(err) => log::warn!("desktop context menu: no rows before a stream starts: {err}"),
   }
   match &menus.camera {
      Ok(menu) => targets::install_camera(image, menu),
      Err(err) => log::warn!("menus: nothing on the camera: {err}"),
   }
}

fn install_quality(image: &Image<'static>, menu: &QualityMenu) {
   CHECKED.get_or_init(|| menu.checked);
   let what = "menus: can't follow stream quality";
   if unsafe { QUALITY.at_builder(image, menu.rows, quality_built, what) } {
      stream::found_pick(menu.pick);
      hooked("the stream quality menu", menu.rows);
   }
}

unsafe extern "C" fn quality_built(out: *mut Parts, app: *mut c_void) -> *mut Parts {
   let made = unsafe { QUALITY.function()(out, app) };
   if let (Some(menu), Some(checked)) = (menu(), CHECKED.get())
      && !out.is_null()
   {
      guarded(|| {
         if let Some([kind, value]) = unsafe { picked_quality(menu, out, *checked) } {
            stream::showed(kind, value);
         }
      });
      unsafe { append_rows(out, Target::place(WhereInMenu::StreamQuality)) };
   }
   made
}

unsafe fn picked_quality(menu: &Menu, list: *const Parts, checked: usize) -> Option<[u32; 2]> {
   const PICK_BYTES: usize = 0x18;
   const ON: u8 = 1;
   let at = &menu.at;
   let checked = at.entry.at + checked;
   unsafe { items(list, at.bytes) }.find_map(|item| {
      let held = menu.held(item).filter(|_| item.get(checked) == Some(&ON))?;
      unsafe { held.table() }.filter(|table| table.size == PICK_BYTES)?;
      let pick: [u32; 2] = unsafe { held.captured() };
      stream::can_pick(pick[0]).then_some(pick)
   })
}

unsafe extern "C" fn watched_built(out: *mut Parts, a1: usize, a2: usize, a3: usize) -> *mut Parts {
   let made = unsafe { WATCHED.function()(out, a1, a2, a3) };
   if !out.is_null() && unsafe { (*out).len } > 0 {
      unsafe { append_rows(out, Target::place(WhereInMenu::WatchedStream)) };
   }
   made
}

fn install_start(image: &Image<'static>, menu: &StartMenu) {
   let rows = "menus: can't follow the rows of stream options";
   let build = "menus: can't follow stream options";
   if unsafe {
      BOXED.at_entry(image, menu.boxed, boxed, rows)
         && START.at_builder(image, menu.build, start_built, build)
   } {
      hooked("the stream options", menu.build);
   }
}

unsafe extern "C" fn start_built(out: *mut c_void, app: *mut c_void) -> *mut c_void {
   let before = STARTING.replace(is_used(WhereInMenu::StreamQuality));
   let made = unsafe { START.function()(out, app) };
   STARTING.set(before);
   made
}

unsafe extern "C" fn boxed(list: *mut Parts) -> *mut c_void {
   if !list.is_null() && STARTING.replace(false) {
      unsafe { append_rows(list, Target::place(WhereInMenu::StreamQuality)) };
   }
   unsafe { BOXED.function()(list) }
}

pub(super) fn install_folders(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = FOLDER_MENU.get(ix).and_then(|menu| {
      let plain = Plain::new(&menu.items)?;
      Ok((menu, plain))
   });
   let menu = match found {
      Ok(found) => &FOLDERS_AT.get_or_init(|| found).0,
      Err(err) => return log::warn!("menus: {err}, nothing on folders"),
   };
   let open = "menus: can't follow the submenu of folders";
   let rows = "menus: can't follow folders";
   if answer_picks::<FOLDERS>(image, menu.select, menu.action_tag)
      && unsafe {
         FOLDER_MENU_UP.at_builder(image, menu.open, folder_opened, open)
            && FOLDER.at_builder(image, menu.build, folder_built, rows)
      }
   {
      hooked("the menu on folders", menu.build);
   }
}

unsafe extern "C" fn folder_built(
   out: *mut Parts,
   a1: usize,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
) -> *mut Parts {
   let made = unsafe { FOLDER.function()(out, a1, a2, a3, a4, a5) };
   if let Some((menu, plain)) = FOLDERS_AT.get()
      && !out.is_null()
      && is_used(WhereInMenu::Folder)
   {
      guarded(|| unsafe { add_folder_rows(menu, plain, out) });
   }
   made
}

unsafe fn add_folder_rows(menu: &FolderMenu, plain: &Plain, list: *mut Parts) {
   let target = Target::place(WhereInMenu::Folder);
   let shown = entries_for(target);
   if shown.is_empty() {
      return;
   }
   unsafe { push_separator(plain.rows, list, menu.separator) };
   for shown in shown {
      unsafe {
         if shown.children.is_empty() {
            plain.push_action(list, &shown.entry, target, Some(menu.mark));
         } else {
            plain.push_submenu(list, &shown.entry, menu.submenu);
         }
      }
   }
}

unsafe extern "C" fn folder_opened(
   out: *mut Parts,
   a1: usize,
   a2: usize,
   id: *const u8,
   len: usize,
) -> *mut Parts {
   let parent = unsafe { opened_submenu(id, len) }.filter(|_| !out.is_null());
   let (Some(parent), Some((menu, plain))) = (parent, FOLDERS_AT.get()) else {
      return unsafe { FOLDER_MENU_UP.function()(out, a1, a2, id, len) };
   };
   unsafe { out.write(Parts::empty(WORD)) };
   guarded(|| {
      let target = Target::place(WhereInMenu::Folder);
      for entry in rows_below(parent, target) {
         unsafe { plain.push_action(out, &entry, target, Some(menu.mark)) };
      }
   });
   out
}

pub(super) fn install_roles(image: &Image<'static>, ix: &LazyMap<'_>) {
   let at = match get("menu::role_menu", || role_menu(ix)) {
      Ok(found) => found.opened,
      Err(err) => return log::warn!("menus: {err}, nothing on roles"),
   };
   let what = "menus: can't follow roles";
   if unsafe { ROLE.at_call(image, at, role_opened, what) } {
      hooked("the role menu", at);
   }
}

unsafe extern "C" fn role_opened(
   window: usize,
   opened: usize,
   x: f32,
   y: f32,
   list: *mut Parts,
   extra: usize,
) -> usize {
   if let Some(menu) = menu()
      && !list.is_null()
      && is_used(WhereInMenu::Role)
   {
      let role = guarded(|| unsafe { role_of(menu, list) });
      if let Some(role) = role.flatten() {
         unsafe { append_rows(list, Target::new(WhereInMenu::Role, role)) };
      }
   }
   unsafe { ROLE.function()(window, opened, x, y, list, extra) }
}

unsafe fn role_of(menu: &Menu, list: *const Parts) -> Option<u64> {
   let first = unsafe { items(list, menu.at.bytes) }.next()?;
   let held = menu.held(first)?;
   let words: [usize; 3] = unsafe { held.captured() };
   let (start, len) = text_in(words)?;
   unsafe { words_at(std::ptr::with_exposed_provenance(start), len) }?
      .parse()
      .ok()
}

fn text_in(words: [usize; 3]) -> Option<(usize, usize)> {
   const LOWEST_ADDRESS: usize = 0x1_0000;
   const MOST_DIGITS: usize = 20;
   let at = words.iter().position(|word| *word >= LOWEST_ADDRESS)?;
   let len = words[(at + 1) % 3].min(words[(at + 2) % 3]);
   (1..=MOST_DIGITS).contains(&len).then_some((words[at], len))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_role_is_read_from_the_words_of_its_text() {
      let start = 0x7FF0_0000_0000;
      for words in [[18, start, 18], [start, 18, 32], [32, start, 18], [
         18, 32, start,
      ]] {
         assert_eq!(text_in(words), Some((start, 18)), "{words:?}");
      }
      for words in [[0; 3], [18, 18, 18], [0, start, 18], [64, start, 32]] {
         assert_eq!(text_in(words), None, "{words:?}");
      }
   }
}
