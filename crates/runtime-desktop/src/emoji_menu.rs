use std::{
   ffi::c_void,
   ptr,
   sync::{
      Arc,
      Mutex,
      OnceLock,
      PoisonError,
      RwLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
   time::Duration,
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   ChoiceSpec,
   IconSpec,
   PickedEmoji,
   PickedSticker,
   UiRefusal,
   WasmEmojiAction,
   WasmStickerAction,
};
use phoenix_sigs::{
   layout::SCRATCH_CAP,
   locate::{
      emoji_menu::{
         EmojiShape,
         PickerMenu,
      },
      menu::ItemMenu,
   },
};
use serde_json::Value as Json;

use crate::{
   context_menu,
   gif_menu,
   gpui::{
      self,
      RcFnVtbl,
      Scratch,
   },
};

type BuildFn = unsafe extern "C" fn(*mut u8, *const u8, *const u8, usize, usize) -> *mut u8;
type ShapeFn = unsafe extern "C" fn(*mut u8, *const u8, usize, usize, usize, usize) -> *mut u8;
type RowsFn = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
type PickedFn = unsafe extern "C" fn(*const u8, *const u8, *mut c_void, usize);
type Text = [u64; 3];
type ItemNewFn = unsafe extern "C" fn(*mut u8, *const u8, usize, *const Text) -> *mut u8;
type TextFn = unsafe extern "C" fn(*mut Text, *const u8, usize) -> *mut Text;
type ItemPushFn = unsafe extern "C" fn(*mut u8, *mut u8);

struct Picker {
   found: PickerMenu,
   new:   ItemNewFn,
   text:  TextFn,
   push:  ItemPushFn,
}

#[derive(Clone)]
struct Row {
   action: u64,
   label:  String,
   icon:   Option<String>,
}

struct Rows {
   rows:   RwLock<Vec<Row>>,
   active: AtomicBool,
}

struct Click {
   action: u64,
   emoji:  Arc<PickedEmoji>,
}

static BUILD: OnceLock<BuildFn> = OnceLock::new();
static SHAPE: OnceLock<EmojiShape> = OnceLock::new();
static SHAPE_ORIG: OnceLock<ShapeFn> = OnceLock::new();
static PENDING: Mutex<Option<PickedEmoji>> = Mutex::new(None);
static EMOJI_ROWS: Rows = Rows::new();
static STICKER_ROWS: Rows = Rows::new();
static PICKER: OnceLock<Picker> = OnceLock::new();
static ROWS_ORIG: OnceLock<RowsFn> = OnceLock::new();
static EMOJI_PICKED_ORIG: OnceLock<PickedFn> = OnceLock::new();
static STICKER_PICKED_ORIG: OnceLock<PickedFn> = OnceLock::new();
static SHOWN_EMOJI: Mutex<Option<PickedEmoji>> = Mutex::new(None);
static SHOWN_STICKER: Mutex<Option<PickedSticker>> = Mutex::new(None);

static CLICK_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: drop_click as *const c_void,
   size:          size_of::<u64>(),
   align:         align_of::<u64>(),
   call_once:     pressed as *const c_void,
   call_mut:      pressed as *const c_void,
   call:          pressed as *const c_void,
   extra:         ptr::null(),
};

const MAX_TEXT: usize = 256;
const MAX_ROWS: usize = 64;
const EMOJI_ID: &str = "velacord-emoji-";
const STICKER_ID: &str = "velacord-sticker-";
const INLINE_ID: u8 = 0x18;
const GUILD_STICKER: u64 = 2;
const MENU_GONE: Duration = Duration::from_millis(80);
const PICKER_GONE: Duration = Duration::from_millis(150);

impl Rows {
   const fn new() -> Self {
      Self {
         rows:   RwLock::new(Vec::new()),
         active: AtomicBool::new(false),
      }
   }

   fn active(&self) -> bool {
      self.active.load(Ordering::Acquire)
   }

   fn all(&self) -> Vec<Row> {
      self
         .rows
         .read()
         .map_or_else(|_| Vec::new(), |rows| rows.clone())
   }

   fn action(&self, slot: usize) -> Option<u64> {
      self
         .rows
         .read()
         .ok()
         .and_then(|rows| rows.get(slot).map(|row| row.action))
   }

   fn add(&self, action: u64, row: &ChoiceSpec) -> Result<(), UiRefusal> {
      let icon = match &row.icon {
         Some(IconSpec::Mana(name)) => Some(name.clone()),
         Some(IconSpec::Svg(_) | IconSpec::Url(_)) | None => None,
      };
      let mut rows = self.rows.write().unwrap_or_else(PoisonError::into_inner);
      if rows.len() >= MAX_ROWS {
         return Err(UiRefusal::Failed);
      }
      self.active.store(true, Ordering::Release);
      rows.push(Row {
         action,
         label: row.label.clone(),
         icon,
      });
      drop(rows);
      Ok(())
   }

   fn remove(&self, action: u64) {
      let mut rows = self.rows.write().unwrap_or_else(PoisonError::into_inner);
      rows.retain(|row| row.action != action);
      self.active.store(!rows.is_empty(), Ordering::Release);
   }
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   if !crate::X86_CODE {
      return;
   }
   install_shape(image, ix);
   install_picker(image, ix);
   if !gif_menu::ready() {
      log::warn!("emoji menu: the GIF menu items were not found");
      return;
   }
   let found = match crate::located::EMOJI_MENU.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("emoji menu: {err}");
         return;
      },
   };
   let Some(orig) = (unsafe {
      crate::hook::<BuildFn>(
         image,
         found.build,
         build as *const () as usize,
         "emoji menu: hook failed",
      )
   }) else {
      return;
   };
   let _ = BUILD.set(orig);
   log::info!("emoji menu: hooked {found:x?}");
}

fn install_shape(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::EMOJI_SHAPE.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("emoji menu: emoji shape: {err}");
         return;
      },
   };
   let _ = SHAPE.set(found);
   let Some(orig) = (unsafe {
      crate::hook::<ShapeFn>(
         image,
         found.build,
         shaped as *const () as usize,
         "emoji menu: emoji shape hook failed",
      )
   }) else {
      return;
   };
   let _ = SHAPE_ORIG.set(orig);
   log::info!("emoji menu: hooked {found:x?}");
}

fn install_picker(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let (found, items) = match crate::located::PICKER_MENU
      .get(ix)
      .and_then(|found| Ok((found, server_items(ix)?)))
   {
      Ok(found) => found,
      Err(err) => {
         log::warn!("emoji menu: picker: {err}");
         return;
      },
   };
   if items.bytes > SCRATCH_CAP || found.icon + 2 > items.bytes {
      log::warn!("emoji menu: picker item is {:#x} bytes", items.bytes);
      return;
   }
   let picker = unsafe {
      Picker {
         found,
         new: std::mem::transmute::<usize, ItemNewFn>(items.make),
         text: std::mem::transmute::<usize, TextFn>(items.label),
         push: std::mem::transmute::<usize, ItemPushFn>(items.add),
      }
   };
   let _ = PICKER.set(picker);
   let Some(emoji) = (unsafe {
      crate::hook::<PickedFn>(
         image,
         found.emoji_picked,
         emoji_picked as *const () as usize,
         "emoji menu: picker click hook failed",
      )
   }) else {
      return;
   };
   let _ = EMOJI_PICKED_ORIG.set(emoji);
   let sticker = unsafe {
      crate::hook::<PickedFn>(
         image,
         found.sticker_picked,
         sticker_picked as *const () as usize,
         "emoji menu: sticker click hook failed",
      )
   };
   if let Some(sticker) = sticker {
      let _ = STICKER_PICKED_ORIG.set(sticker);
   }
   let Some(rows) = (unsafe {
      crate::hook::<RowsFn>(
         image,
         found.rows,
         picker_rows as *const () as usize,
         "emoji menu: picker rows hook failed",
      )
   }) else {
      return;
   };
   let _ = ROWS_ORIG.set(rows);
   log::info!("emoji menu: hooked the picker {found:x?}");
}

fn server_items(ix: &crate::located::LazyIndex<'_>) -> phoenix_sigs::Found<ItemMenu> {
   crate::located::TARGET_MENUS
      .get(ix)?
      .guild?
      .plain
      .ok_or_else(|| "the server menu has no item rows".to_owned())
}

pub fn added(action: &WasmEmojiAction) -> Result<(), UiRefusal> {
   let shown = BUILD.get().is_some() || ROWS_ORIG.get().is_some();
   if SHAPE_ORIG.get().is_none() || !shown || !gpui::located() {
      return Err(UiRefusal::NotFoundInThisBuild);
   }
   EMOJI_ROWS.add(action.id, &action.row)
}

pub fn removed(action: u64) {
   EMOJI_ROWS.remove(action);
}

pub fn sticker_added(action: &WasmStickerAction) -> Result<(), UiRefusal> {
   if ROWS_ORIG.get().is_none() || STICKER_PICKED_ORIG.get().is_none() || !gpui::located() {
      return Err(UiRefusal::NotFoundInThisBuild);
   }
   STICKER_ROWS.add(action.id, &action.row)
}

pub fn sticker_removed(action: u64) {
   STICKER_ROWS.remove(action);
}

unsafe extern "C" fn shaped(
   out: *mut u8,
   emoji: *const u8,
   third: usize,
   fourth: usize,
   fifth: usize,
   sixth: usize,
) -> *mut u8 {
   if EMOJI_ROWS.active()
      && !emoji.is_null()
      && let Some(shape) = SHAPE.get()
   {
      let picked = unsafe { emoji_at(shape, emoji) };
      *PENDING.lock().unwrap_or_else(PoisonError::into_inner) = picked;
   }
   unsafe { SHAPE_ORIG.wait()(out, emoji, third, fourth, fifth, sixth) }
}

unsafe fn emoji_at(shape: &EmojiShape, emoji: *const u8) -> Option<PickedEmoji> {
   let word = |at: usize| unsafe { emoji.add(at).cast::<u64>().read_unaligned() };
   if word(shape.tag) == 0 || word(shape.unicode) != 0 {
      return None;
   }
   let name = unsafe { text_at(emoji.add(shape.name)) }.filter(|name| !name.is_empty())?;
   Some(PickedEmoji {
      id: word(shape.id),
      name,
      animated: unsafe { emoji.add(shape.animated).read() } != 0,
   })
}

fn pending() -> Option<PickedEmoji> {
   PENDING
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .take()
}

unsafe extern "C" fn build(
   out: *mut u8,
   context: *const u8,
   link: *const u8,
   state: usize,
   location: usize,
) -> *mut u8 {
   let emoji = (EMOJI_ROWS.active() && !context.is_null() && !out.is_null())
      .then(pending)
      .flatten();
   let ret = unsafe { BUILD.wait()(out, context, link, state, location) };
   if let Some(emoji) = emoji {
      let _ = std::panic::catch_unwind(|| append(out, emoji));
   }
   ret
}

fn append(out: *mut u8, emoji: PickedEmoji) {
   let emoji = Arc::new(emoji);
   for (slot, row) in EMOJI_ROWS.all().iter().enumerate() {
      let click = Box::new(Click {
         action: row.action,
         emoji:  Arc::clone(&emoji),
      });
      let Some(rc) = gpui::alloc_rc_box(click) else {
         return;
      };
      let id = format!("velacord-emoji-action-{slot}");
      gif_menu::push_row(out, &id, &row.label, row.icon.as_deref(), rc, &CLICK_VTBL);
   }
}

unsafe extern "C" fn picker_rows(out: *mut u8, context: *const u8, link: usize) -> *mut u8 {
   let ret = unsafe { ROWS_ORIG.wait()(out, context, link) };
   if !context.is_null()
      && !out.is_null()
      && let Some(picker) = PICKER.get()
   {
      let _ = std::panic::catch_unwind(|| unsafe { add_picker_rows(picker, out, context) });
   }
   ret
}

unsafe fn add_picker_rows(picker: &Picker, out: *mut u8, context: *const u8) {
   let sticker = unsafe { context.add(picker.found.sticker).read() } == 1;
   if sticker {
      if !STICKER_ROWS.active() {
         return;
      }
      let id = unsafe {
         context
            .add(picker.found.sticker_id)
            .cast::<u64>()
            .read_unaligned()
      };
      let found = guild_sticker(id);
      let shown = found.is_some();
      *SHOWN_STICKER.lock().unwrap_or_else(PoisonError::into_inner) = found;
      if shown {
         append_picker(picker, out, &STICKER_ROWS, STICKER_ID);
      }
      return;
   }
   if !EMOJI_ROWS.active() {
      return;
   }
   let emoji = pending();
   let shown = emoji.is_some();
   *SHOWN_EMOJI.lock().unwrap_or_else(PoisonError::into_inner) = emoji;
   if shown {
      append_picker(picker, out, &EMOJI_ROWS, EMOJI_ID);
   }
}

fn append_picker(picker: &Picker, out: *mut u8, rows: &Rows, prefix: &str) {
   for (slot, row) in rows.all().iter().enumerate() {
      let id = format!("{prefix}{slot}");
      let mut label: Text = [0; 3];
      let mut item = Scratch::<SCRATCH_CAP>::zeroed();
      unsafe {
         (picker.text)(&raw mut label, row.label.as_ptr(), row.label.len());
         (picker.new)(item.as_mut_ptr(), id.as_ptr(), id.len(), &raw const label);
      }
      if let Some(icon) = context_menu::map_icon(row.icon.as_deref()) {
         item.put(picker.found.icon, icon);
      }
      unsafe { (picker.push)(out, item.as_mut_ptr()) };
   }
}

fn guild_sticker(id: u64) -> Option<PickedSticker> {
   let files = phoenix_runtime::state()?.files_dir();
   let database = phoenix_runtime::store::database(&files).ok()?;
   let found = phoenix_runtime::store::query(
      &database,
      "SELECT CAST(v AS TEXT) AS v FROM guild_stickers WHERE CAST(v AS TEXT) LIKE ?",
      &[format!("%\"{id}\"%")],
   );
   let rows = match found {
      Ok(rows) => rows,
      Err(err) => {
         log::warn!("emoji menu: looking up sticker {id}: {err}");
         return None;
      },
   };
   rows
      .rows
      .iter()
      .filter_map(|row| serde_json::from_str::<Json>(row.first()?.text()?).ok())
      .find_map(|stickers| {
         stickers
            .as_array()?
            .iter()
            .find_map(|sticker| sticker_of(sticker, id))
      })
}

fn sticker_of(sticker: &Json, id: u64) -> Option<PickedSticker> {
   let same = sticker.get("id")?.as_str()?.parse::<u64>().ok()? == id;
   let guild = sticker.get("type")?.as_u64()? == GUILD_STICKER;
   if !same || !guild {
      return None;
   }
   Some(PickedSticker {
      id,
      name: sticker.get("name")?.as_str()?.to_owned(),
      format_type: sticker.get("format_type")?.as_u64()?,
   })
}

unsafe extern "C" fn emoji_picked(
   capture: *const u8,
   id: *const u8,
   cx: *mut c_void,
   extra: usize,
) {
   let Some(slot) = (unsafe { picked_slot(id, EMOJI_ID) }) else {
      unsafe { EMOJI_PICKED_ORIG.wait()(capture, id, cx, extra) };
      return;
   };
   let emoji = SHOWN_EMOJI
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone();
   if let (Some(action), Some(emoji)) = (EMOJI_ROWS.action(slot), emoji) {
      after_picker(move || phoenix_runtime::wasm_emoji_press(action, emoji));
   }
}

unsafe extern "C" fn sticker_picked(
   capture: *const u8,
   id: *const u8,
   cx: *mut c_void,
   extra: usize,
) {
   let Some(slot) = (unsafe { picked_slot(id, STICKER_ID) }) else {
      unsafe { STICKER_PICKED_ORIG.wait()(capture, id, cx, extra) };
      return;
   };
   let sticker = SHOWN_STICKER
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone();
   if let (Some(action), Some(sticker)) = (STICKER_ROWS.action(slot), sticker) {
      after_picker(move || phoenix_runtime::wasm_sticker_press(action, sticker));
   }
}

fn after_picker(press: impl FnOnce() + Send + 'static) {
   let spawned = std::thread::Builder::new()
      .name("velacord-picker-close".to_owned())
      .spawn(move || {
         std::thread::sleep(MENU_GONE);
         if crate::system::press_escape() {
            std::thread::sleep(PICKER_GONE);
         }
         press();
      });
   if let Err(err) = spawned {
      log::warn!("emoji menu: starting the press thread: {err}");
   }
}

unsafe fn picked_slot(id: *const u8, prefix: &str) -> Option<usize> {
   if id.is_null() {
      return None;
   }
   let len = unsafe { id.read() };
   if len >= INLINE_ID {
      return None;
   }
   let bytes = unsafe { std::slice::from_raw_parts(id.add(1), usize::from(len)) };
   std::str::from_utf8(bytes)
      .ok()?
      .strip_prefix(prefix)?
      .parse()
      .ok()
}

unsafe fn text_at(field: *const u8) -> Option<String> {
   let (capacity, data, len) = unsafe {
      (
         field.cast::<usize>().read_unaligned(),
         field.add(8).cast::<*const u8>().read_unaligned(),
         field.add(16).cast::<usize>().read_unaligned(),
      )
   };
   if capacity > isize::MAX as usize || data.is_null() || len > capacity || len > MAX_TEXT {
      return None;
   }
   let bytes = unsafe { std::slice::from_raw_parts(data, len) };
   std::str::from_utf8(bytes).ok().map(str::to_owned)
}

unsafe extern "C" fn drop_click(data: *mut *mut Click) {
   drop(unsafe { Box::from_raw(data.read()) });
}

unsafe extern "C" fn pressed(
   data: *const *const Click,
   _event: *const c_void,
   window: *mut c_void,
   app: *mut c_void,
) {
   let click = unsafe { &*data.read() };
   let (action, emoji) = (click.action, (*click.emoji).clone());
   #[cfg(any(x86_desktop, target_os = "macos"))]
   let closed = unsafe { crate::gpui_shortcuts::press(window, app, b"e") };
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   let closed = {
      let _ = (window, app);
      false
   };
   if !closed {
      phoenix_runtime::wasm_emoji_press(action, emoji);
      return;
   }
   let spawned = std::thread::Builder::new()
      .name("velacord-emoji-press".to_owned())
      .spawn(move || {
         std::thread::sleep(PICKER_GONE);
         phoenix_runtime::wasm_emoji_press(action, emoji);
      });
   if let Err(err) = spawned {
      log::warn!("emoji menu: starting the press thread: {err}");
   }
}
