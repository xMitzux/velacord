use std::{
   ffi::c_void,
   sync::{
      Mutex,
      OnceLock,
   },
   thread,
   time::Duration,
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   Denied,
   LookOfRow,
   PickedEmoji,
   PickedSticker,
   WasmEmojiAction,
   WasmStickerAction,
};
use phoenix_sigs::{
   layout::SCRATCH_BYTES,
   locate::{
      emoji_menu::{
         EmojiShape,
         PickerMenu,
      },
      menu::{
         AddRow,
         ItemMenu,
      },
   },
};
use serde_json::Value as Json;

use crate::{
   context_menu,
   detour::{
      Original,
      function_at,
      guarded,
   },
   discord::memory::VecParts,
   gif_menu::{
      self,
      Row,
   },
   gpui::{
      self,
      ClosureTable,
      Make2,
      Make3,
      Scratch,
   },
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
   switches::{
      Added,
      Owned,
      locked,
   },
   threads,
};

type BuildMenuCall = unsafe extern "C" fn(*mut u8, *const u8, *const u8, usize, usize) -> *mut u8;
type ShapeCall = unsafe extern "C" fn(*mut u8, *const u8, usize, usize, usize, usize) -> *mut u8;
type RowsCall = Make2<u8, *const u8, usize>;
type PickedCall = unsafe extern "C" fn(*const u8, *const u8, *mut c_void, usize);
type Text = [u64; 3];

struct Picker {
   found: PickerMenu,
   new:   Make3<u8, *const u8, usize, *const Text>,
   text:  Make2<Text, *const u8, usize>,
   push:  unsafe extern "C" fn(*mut u8, *mut u8),
}

impl Owned for Row {
   fn id(&self) -> u64 {
      self.action
   }
}

struct Kind<T> {
   prefix: &'static str,
   rows:   Added<Row>,
   shown:  Mutex<Option<T>>,
   picked: Original<PickedCall>,
}

type Click = (u64, PickedEmoji);

static BUILD: Original<BuildMenuCall> = Original::new();
static SHAPE: OnceLock<EmojiShape> = OnceLock::new();
static SHAPE_ORIG: Original<ShapeCall> = Original::new();
static PENDING: Mutex<Option<PickedEmoji>> = Mutex::new(None);
static EMOJIS: Kind<PickedEmoji> = Kind::new("velacord-emoji-");
static STICKERS: Kind<PickedSticker> = Kind::new("velacord-sticker-");
static PICKER: OnceLock<Picker> = OnceLock::new();
static ROWS_BEFORE: Original<RowsCall> = Original::new();

static TABLE_FOR_CLICKS: ClosureTable = ClosureTable::owning::<Click>(pressed as *const c_void);

const LETTERS_AT_MOST: usize = 256;
const ROWS_AT_MOST: usize = 64;
const INLINE_NUMBER: u8 = 0x18;
const GUILD_STICKER: u64 = 2;
const MENU_GONE: Duration = Duration::from_millis(80);
const PICKER_GONE: Duration = Duration::from_millis(150);

impl<T: Clone + Send + 'static> Kind<T> {
   const fn new(prefix: &'static str) -> Self {
      Self {
         prefix,
         rows: Added::none(),
         shown: Mutex::new(None),
         picked: Original::new(),
      }
   }

   fn add(&self, action: u64, look: &LookOfRow) -> Result<(), Denied> {
      let is_added = self
         .rows
         .put(Row::new(action, look), |rows| rows.len() <= ROWS_AT_MOST);
      is_added.then_some(()).ok_or(Denied::Failed)
   }

   fn offer(&self, picker: &Picker, out: *mut u8, item: Option<T>) {
      let is_ours = item.is_some();
      *locked(&self.shown) = item;
      if !is_ours {
         return;
      }
      let rows = self.rows.items().clone();
      for (slot, row) in rows.iter().enumerate() {
         let id = format!("{}{slot}", self.prefix);
         let mut label: Text = [0; 3];
         let mut item = Scratch::<SCRATCH_BYTES>::zeroed();
         unsafe {
            (picker.text)(&raw mut label, row.label.as_ptr(), row.label.len());
            (picker.new)(item.as_mut_ptr(), id.as_ptr(), id.len(), &raw const label);
         }
         if let Some(icon) = context_menu::match_icon(row.icon.as_deref()) {
            item.put(picker.found.icon, icon);
         }
         unsafe { (picker.push)(out, item.as_mut_ptr()) };
      }
   }

   unsafe fn press(&self, id: *const u8, tell: fn(u64, T)) -> bool {
      let Some(slot) = (unsafe { picked_slot(id, self.prefix) }) else {
         return false;
      };
      let action = self.rows.items().get(slot).map(|row| row.action);
      let shown = locked(&self.shown).clone();
      if let Some((action, shown)) = action.zip(shown) {
         after_picker(move || tell(action, shown));
      }
      true
   }
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   if !crate::X86_STUB {
      return;
   }
   install_shape(image, ix);
   install_picker(image, ix);
   if !gif_menu::ready() {
      log::warn!("emoji menu: the GIF menu items were not found");
      return;
   }
   if let Some(found) = located::EMOJI_MENU.get(ix).or_warn("emoji menu", "")
      && unsafe { BUILD.at_entry(image, found.build, build, "emoji menu: can't follow it") }
   {
      log::info!("emoji menu: hooked {found:x?}");
   }
}

fn install_shape(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::EMOJI_SHAPE.get(ix);
   if let Some(found) = found.or_warn("emoji menu: emoji shape", "") {
      let what = "emoji menu: emoji shape hook failed";
      SHAPE.get_or_init(|| found);
      if unsafe { SHAPE_ORIG.at_entry(image, found.build, shaped, what) } {
         log::info!("emoji menu: hooked {found:x?}");
      }
   }
}

fn install_picker(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::PICKER_MENU
      .get(ix)
      .and_then(|found| Ok((found, server_items(ix)?)));
   let Some((found, items)) = found.or_warn("emoji menu: picker", "") else {
      return;
   };
   let AddRow::Push(push) = items.add else {
      log::warn!("emoji menu: the picker pushes its rows itself");
      return;
   };
   if items.bytes > SCRATCH_BYTES || found.icon + 2 > items.bytes {
      log::warn!("emoji menu: picker item is {:#x} bytes", items.bytes);
      return;
   }
   PICKER.get_or_init(|| {
      Picker {
         found,
         new: function_at(items.make),
         text: function_at(items.label),
         push: function_at(push),
      }
   });
   let click = "emoji menu: picker click hook failed";
   let sticker = "emoji menu: sticker click hook failed";
   let rows = "emoji menu: picker rows hook failed";
   unsafe {
      let hooked = EMOJIS
         .picked
         .at_entry(image, found.took_emoji, took_emoji, click);
      if !hooked {
         return;
      }
      STICKERS
         .picked
         .at_entry(image, found.took_sticker, took_sticker, sticker);
      if ROWS_BEFORE.at_entry(image, found.rows, picker_rows, rows) {
         log::info!("emoji menu: hooked the picker {found:x?}");
      }
   }
}

fn server_items(ix: &LazyMap<'_>) -> phoenix_sigs::Found<ItemMenu> {
   located::TARGET_MENUS
      .get(ix)?
      .guild?
      .plain
      .ok_or_else(|| "no rows in the server menu".to_owned())
}

pub fn added(action: &WasmEmojiAction) -> Result<(), Denied> {
   let shown = BUILD.is_hooked() || ROWS_BEFORE.is_hooked();
   if !SHAPE_ORIG.is_hooked() || !shown || !gpui::located() {
      return Err(Denied::NotFoundInThisBuild);
   }
   EMOJIS.add(action.id, &action.row)
}

pub fn removed(action: u64) {
   EMOJIS.rows.remove(action);
}

pub fn sticker_added(action: &WasmStickerAction) -> Result<(), Denied> {
   if !ROWS_BEFORE.is_hooked() || !STICKERS.picked.is_hooked() || !gpui::located() {
      return Err(Denied::NotFoundInThisBuild);
   }
   STICKERS.add(action.id, &action.row)
}

pub fn sticker_removed(action: u64) {
   STICKERS.rows.remove(action);
}

unsafe extern "C" fn shaped(
   out: *mut u8,
   emoji: *const u8,
   third: usize,
   fourth: usize,
   fifth: usize,
   sixth: usize,
) -> *mut u8 {
   if !EMOJIS.rows.is_empty()
      && !emoji.is_null()
      && let Some(shape) = SHAPE.get()
   {
      *locked(&PENDING) = unsafe { emoji_at(shape, emoji) };
   }
   unsafe { SHAPE_ORIG.function()(out, emoji, third, fourth, fifth, sixth) }
}

unsafe fn emoji_at(shape: &EmojiShape, emoji: *const u8) -> Option<PickedEmoji> {
   let word = |at: usize| unsafe { emoji.add(at).cast::<u64>().read_unaligned() };
   if word(shape.tag) == 0 || word(shape.unicode) != 0 {
      return None;
   }
   let name = unsafe { words_at(emoji.add(shape.name)) }.filter(|name| !name.is_empty())?;
   Some(PickedEmoji {
      id: word(shape.id),
      name,
      animated: unsafe { emoji.add(shape.animated).read() } != 0,
   })
}

unsafe extern "C" fn build(
   out: *mut u8,
   context: *const u8,
   link: *const u8,
   state: usize,
   location: usize,
) -> *mut u8 {
   let wanted = !EMOJIS.rows.is_empty() && !context.is_null() && !out.is_null();
   let emoji = wanted.then(|| locked(&PENDING).take()).flatten();
   let menu = unsafe { BUILD.function()(out, context, link, state, location) };
   if let Some(emoji) = emoji {
      guarded(|| append(out, &emoji));
   }
   menu
}

fn append(out: *mut u8, emoji: &PickedEmoji) {
   let rows = EMOJIS.rows.items().clone();
   for (
      slot,
      Row {
         action,
         label,
         icon,
      },
   ) in rows.into_iter().enumerate()
   {
      let click: Box<Click> = Box::new((action, emoji.clone()));
      if let Some(click) = gpui::new_rc_box(click) {
         let id = format!("velacord-emoji-action-{slot}");
         gif_menu::push_row(out, &id, &label, icon.as_deref(), click, &TABLE_FOR_CLICKS);
      }
   }
}

unsafe extern "C" fn picker_rows(out: *mut u8, context: *const u8, link: usize) -> *mut u8 {
   let rows = unsafe { ROWS_BEFORE.function()(out, context, link) };
   if let Some(picker) = PICKER.get()
      && !(context.is_null() || out.is_null())
   {
      guarded(|| unsafe { add_picker_rows(picker, out, context) });
   }
   rows
}

unsafe fn add_picker_rows(picker: &Picker, out: *mut u8, context: *const u8) {
   let is_sticker = unsafe { context.add(picker.found.sticker).read() } == 1;
   if is_sticker && !STICKERS.rows.is_empty() {
      let id = unsafe { context.add(picker.found.id_of_sticker).cast::<u64>() };
      let id = unsafe { id.read_unaligned() };
      STICKERS.offer(picker, out, guild_sticker(id));
   } else if !is_sticker && !EMOJIS.rows.is_empty() {
      EMOJIS.offer(picker, out, locked(&PENDING).take());
   }
}

fn guild_sticker(id: u64) -> Option<PickedSticker> {
   let files = phoenix_runtime::state()?.folder_for_files();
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

unsafe extern "C" fn took_emoji(capture: *const u8, id: *const u8, cx: *mut c_void, extra: usize) {
   if !unsafe { EMOJIS.press(id, phoenix_runtime::wasm_emoji_press) } {
      unsafe { EMOJIS.picked.function()(capture, id, cx, extra) };
   }
}

unsafe extern "C" fn took_sticker(
   capture: *const u8,
   id: *const u8,
   cx: *mut c_void,
   extra: usize,
) {
   if !unsafe { STICKERS.press(id, phoenix_runtime::wasm_sticker_press) } {
      unsafe { STICKERS.picked.function()(capture, id, cx, extra) };
   }
}

fn after_picker(press: impl FnOnce() + Send + 'static) {
   let started = threads::spawn("velacord-picker-close", move || {
      thread::sleep(MENU_GONE);
      if crate::system::press_escape() {
         thread::sleep(PICKER_GONE);
      }
      press();
   });
   if let Err(err) = started {
      log::warn!("emoji menu: its thread didn't start: {err}");
   }
}

unsafe fn picked_slot(id: *const u8, prefix: &str) -> Option<usize> {
   if id.is_null() {
      return None;
   }
   let len = unsafe { id.read() };
   if len >= INLINE_NUMBER {
      return None;
   }
   let bytes = unsafe { std::slice::from_raw_parts(id.add(1), usize::from(len)) };
   std::str::from_utf8(bytes)
      .ok()?
      .strip_prefix(prefix)?
      .parse()
      .ok()
}

unsafe fn words_at(field: *const u8) -> Option<String> {
   let text = unsafe { field.cast::<VecParts>().read_unaligned() };
   let is_readable = text.cap <= isize::MAX as usize
      && text.len <= text.cap.min(LETTERS_AT_MOST)
      && !text.ptr.is_null();
   let bytes = is_readable.then(|| unsafe { std::slice::from_raw_parts(text.ptr, text.len) });
   String::from_utf8(bytes?.to_vec()).ok()
}

unsafe extern "C" fn pressed(
   kept: *const *const Click,
   _: *const c_void,
   window: *mut c_void,
   app: *mut c_void,
) {
   let (action, emoji) = unsafe { &*kept.read() }.clone();
   let tell = move || phoenix_runtime::wasm_emoji_press(action, emoji);
   unsafe { gif_menu::after_closing("emoji", b"e", [window, app], tell) };
}
