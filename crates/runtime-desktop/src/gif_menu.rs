use std::{
   collections::BTreeMap,
   ffi::c_void,
   ptr,
   sync::{
      Arc,
      Mutex,
      OnceLock,
   },
   thread,
   time::Duration,
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   Denied,
   GifRow,
   IconChoice,
   PickedGif,
};
use phoenix_sigs::locate::{
   favorite_media::tile::GifFields,
   gif_menu::{
      ENTRY_BYTES,
      GifItem,
      GifMenu,
      ICON_BYTES,
      MENU_BYTES,
      ROW_BYTES,
   },
};

use crate::{
   context_menu,
   detour::{
      Original,
      X86_CODE,
      function_at,
      guarded,
   },
   gpui::{
      self,
      ClosureTable,
      RcInner,
      Scratch,
      TextRef,
   },
   host::{
      Parts,
      text_at,
   },
   located::{
      GIF_ITEM,
      GIF_MENU,
      LazyMap,
   },
   switches::{
      Flag,
      locked,
   },
};

type OpenFn = unsafe extern "C" fn(menu: *mut u8, url: *const u8, app: usize) -> *mut u8;
type CopyFn = unsafe extern "C" fn(copy: *mut u8, gif: *const u8) -> *mut u8;
type NewItemFn = unsafe extern "C" fn(
   item: *mut u8,
   id: *const u8,
   id_length: usize,
   label: *const TextRef,
) -> *mut u8;
type AddIconFn = unsafe extern "C" fn(with: *mut u8, item: *mut u8, icon: *const u8) -> *mut u8;
type ListenFn = unsafe extern "C" fn(
   listening: *mut u8,
   entry: *mut u8,
   data: *mut RcInner,
   listener: *const ClosureTable,
) -> *mut u8;
type AddItemFn = unsafe extern "C" fn(longer: *mut u8, menu: *mut u8, item: *mut u8) -> *mut u8;

const LONGEST_URL: usize = 8 * 1024;
const MOST_ROWS: usize = 64;
const PICKER_CLOSES: Duration = Duration::from_millis(150);

static OPEN: Original<OpenFn> = Original::new();
static COPY: Original<CopyFn> = Original::new();
static MENU: OnceLock<GifMenu> = OnceLock::new();
static GIF: OnceLock<GifItem> = OnceLock::new();
static ROWS: Mutex<Vec<Row>> = Mutex::new(Vec::new());
static HAS_ROWS: Flag = Flag::off();
static SEEN: Mutex<Seen> = Mutex::new(Seen::none());

static CLICK: ClosureTable = ClosureTable {
   drop_in_place: forget_click as *const c_void,
   ..ClosureTable::for_u64(clicked as *const c_void)
};

#[derive(Clone)]
struct Row {
   icon:   Option<String>,
   label:  String,
   action: u64,
}

struct Click {
   gif:    Arc<PickedGif>,
   action: u64,
}

struct Seen(BTreeMap<String, PickedGif>);

impl Seen {
   const MOST: usize = 256;

   const fn none() -> Self {
      Self(BTreeMap::new())
   }

   fn add(&mut self, url: &str, gif: impl FnOnce() -> PickedGif) {
      if self.0.contains_key(url) {
         return;
      }
      if self.0.len() >= Self::MOST {
         self.0.clear();
      }
      self.0.insert(url.to_owned(), gif());
   }

   fn find(&self, url: &str) -> PickedGif {
      let unknown = || {
         PickedGif {
            url:    url.to_owned(),
            src:    None,
            width:  0,
            height: 0,
         }
      };
      self.0.get(url).cloned().unwrap_or_else(unknown)
   }
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   if !X86_CODE {
      return;
   }
   let found = match GIF_MENU.get(ix) {
      Ok(found) => *MENU.get_or_init(|| found),
      Err(err) => return log::warn!("gif menu: {err}"),
   };
   if !unsafe { OPEN.at_entry(image, found.build, opened, "gif menu: hook failed") } {
      return;
   }
   log::info!("gif menu: hooked {found:x?}");
   match GIF_ITEM.get(ix) {
      Ok(found) => {
         let gif = GIF.get_or_init(|| found);
         unsafe { COPY.at_entry(image, gif.copy, copied, "gif menu: clone hook failed") };
      },
      Err(err) => log::info!("gif menu: {err}, presses carry only the url"),
   }
}

pub fn ready() -> bool {
   MENU.get().is_some()
}

pub fn added(action: &GifRow) -> Result<(), Denied> {
   if !OPEN.is_hooked() || !gpui::located() {
      return Err(Denied::NotFoundInThisBuild);
   }
   let mut rows = locked(&ROWS);
   if rows.len() >= MOST_ROWS {
      return Err(Denied::Failed);
   }
   rows.push(Row {
      action: action.id,
      label:  action.row.label.clone(),
      icon:   match &action.row.icon {
         Some(IconChoice::Mana(name)) => Some(name.clone()),
         _ => None,
      },
   });
   HAS_ROWS.turn(true);
   drop(rows);
   Ok(())
}

pub fn removed(action: u64) {
   let mut rows = locked(&ROWS);
   rows.retain(|row| row.action != action);
   HAS_ROWS.turn(!rows.is_empty());
}

unsafe fn text_in<'a>(field: *const u8) -> Option<&'a str> {
   let held = unsafe { Parts::at(field) };
   let is_whole = held.len <= held.cap && (1..=LONGEST_URL).contains(&held.len);
   is_whole.then(|| unsafe { text_at(held.start(), held.len) })?
}

unsafe extern "C" fn copied(copy: *mut u8, gif: *const u8) -> *mut u8 {
   let made = unsafe { COPY.function()(copy, gif) };
   if HAS_ROWS.is_on()
      && !gif.is_null()
      && let Some(found) = GIF.get()
   {
      guarded(|| unsafe { remember(&mut locked(&SEEN), gif, &found.gif) });
   }
   made
}

unsafe fn remember(seen: &mut Seen, gif: *const u8, found: &GifFields) {
   let text = |field: usize| unsafe { text_in(gif.add(field)) };
   let number = |field: usize| unsafe { gif.add(field).cast::<u32>().read_unaligned() };
   let [wide, tall] = found.size;
   if let Some(url) = text(found.url) {
      seen.add(url, || {
         PickedGif {
            url:    url.to_owned(),
            src:    text(found.gif_src)
               .or_else(|| text(found.src))
               .map(str::to_owned),
            width:  number(wide),
            height: number(tall),
         }
      });
   }
}

unsafe extern "C" fn opened(menu: *mut u8, url: *const u8, app: usize) -> *mut u8 {
   let is_wanted = HAS_ROWS.is_on() && !menu.is_null() && !url.is_null();
   let shown = is_wanted
      .then(|| unsafe { text_in(url) })
      .flatten()
      .map(str::to_owned);
   let made = unsafe { OPEN.function()(menu, url, app) };
   if let Some(shown) = shown {
      guarded(|| {
         let gif = locked(&SEEN).find(&shown);
         add_rows(menu, gif);
      });
   }
   made
}

fn add_rows(menu: *mut u8, gif: PickedGif) {
   let gif = Arc::new(gif);
   let rows = locked(&ROWS).clone();
   for (place, row) in rows.into_iter().enumerate() {
      let click = Click {
         action: row.action,
         gif:    Arc::clone(&gif),
      };
      let Some(click) = gpui::alloc_rc_box(Box::new(click)) else {
         return;
      };
      let id = format!("velacord-gif-action-{place}");
      push_row(menu, &id, &row.label, row.icon.as_deref(), click, &CLICK);
   }
}

pub fn push_row(
   menu: *mut u8,
   id: &str,
   label: &str,
   icon: Option<&str>,
   data: *mut RcInner,
   listener: &'static ClosureTable,
) {
   let Some(found) = MENU.get() else {
      return;
   };
   let new_item = function_at::<NewItemFn>(found.new_item);
   let listen = function_at::<ListenFn>(found.click.listen);
   let add_item = function_at::<AddItemFn>(found.push);

   let id = gpui::intern_str(id);
   let label = TextRef::from_str(label);
   let mut item = Scratch::<ROW_BYTES>::zeroed();
   unsafe { new_item(item.as_mut_ptr(), id.as_ptr(), id.len(), &raw const label) };
   if let Some(icon) = context_menu::map_icon(icon) {
      item = unsafe { with_icon(found, item, icon) };
   }
   let mut listening = Scratch::<ENTRY_BYTES>::zeroed();
   let mut longer = Scratch::<MENU_BYTES>::zeroed();
   unsafe {
      let entry = item.as_mut_ptr().add(found.click.entry.at);
      listen(listening.as_mut_ptr(), entry, data, listener);
      ptr::copy_nonoverlapping(listening.as_ptr(), entry, found.click.entry.bytes);
      add_item(longer.as_mut_ptr(), menu, item.as_mut_ptr());
      ptr::copy_nonoverlapping(longer.as_ptr(), menu, found.bytes);
   }
}

unsafe fn with_icon(
   found: &GifMenu,
   mut item: Scratch<ROW_BYTES>,
   icon: u16,
) -> Scratch<ROW_BYTES> {
   let add_icon = function_at::<AddIconFn>(found.icon.add);
   let mut picture = Scratch::<ICON_BYTES>::zeroed();
   picture.put(0, found.icon.tag);
   picture.put(found.icon.id, icon);
   let mut with = Scratch::zeroed();
   unsafe { add_icon(with.as_mut_ptr(), item.as_mut_ptr(), picture.as_ptr()) };
   with
}

unsafe extern "C" fn forget_click(data: *mut *mut Click) {
   drop(unsafe { Box::from_raw(data.read()) });
}

unsafe extern "C" fn clicked(
   kept: *const *const Click,
   _: *const c_void,
   window: *mut c_void,
   app: *mut c_void,
) {
   let Click { action, gif } = unsafe { &*kept.read() };
   let (action, gif) = (*action, PickedGif::clone(gif));
   let tell = move || phoenix_runtime::wasm_gif_press(action, gif);
   if !unsafe { close_picker(window, app) } {
      return tell();
   }
   let later = thread::Builder::new().name("velacord-gif-press".to_owned());
   let started = later.spawn(move || {
      thread::sleep(PICKER_CLOSES);
      tell();
   });
   if let Err(err) = started {
      log::warn!("gif menu: starting the press thread: {err}");
   }
}

#[cfg(any(x86_desktop, target_os = "macos"))]
unsafe fn close_picker(window: *mut c_void, app: *mut c_void) -> bool {
   unsafe { crate::gpui_shortcuts::press(window, app, b"g") }
}

#[cfg(not(any(x86_desktop, target_os = "macos")))]
const unsafe fn close_picker(_: *mut c_void, _: *mut c_void) -> bool {
   false
}

#[cfg(test)]
mod tests {
   use super::*;

   const FOUND: GifFields = GifFields {
      url:     0,
      src:     24,
      gif_src: 48,
      size:    [72, 76],
   };

   #[repr(C)]
   struct Gif {
      url:     Parts,
      src:     Parts,
      gif_src: Parts,
      size:    [u32; 2],
   }

   const NOTHING: Parts = Parts::empty(1);

   const fn held(text: &'static str) -> Parts {
      Parts {
         cap: text.len(),
         ptr: 0,
         len: text.len(),
      }
   }

   fn place(text: &'static str) -> Parts {
      Parts {
         ptr: text.as_ptr().expose_provenance(),
         ..held(text)
      }
   }

   fn seen(gifs: &[Gif]) -> Seen {
      let mut seen = Seen::none();
      for gif in gifs {
         unsafe { remember(&mut seen, ptr::from_ref(gif).cast(), &FOUND) };
      }
      seen
   }

   #[test]
   fn a_gif_is_remembered_with_its_picture_and_size() {
      let whole = Gif {
         url:     place("https://a/view"),
         src:     place("https://a/video.mp4"),
         gif_src: place("https://a/picture.gif"),
         size:    [320, 200],
      };
      let without = Gif {
         url:     place("https://b/view"),
         src:     place("https://b/video.mp4"),
         gif_src: NOTHING,
         size:    [1, 2],
      };
      let seen = seen(&[whole, without]);

      let whole = seen.find("https://a/view");
      assert_eq!(whole.src.as_deref(), Some("https://a/picture.gif"));
      assert_eq!((whole.width, whole.height), (320, 200));
      let without = seen.find("https://b/view");
      assert_eq!(without.src.as_deref(), Some("https://b/video.mp4"));
      let unknown = seen.find("https://c/view");
      assert_eq!(
         (unknown.url.as_str(), unknown.src),
         ("https://c/view", None)
      );
      assert_eq!((unknown.width, unknown.height), (0, 0));
   }

   #[test]
   fn a_broken_text_is_not_read() {
      let read = |text: Parts| unsafe { text_in((&raw const text).cast()) };

      assert_eq!(read(place("https://a")), Some("https://a"));
      assert_eq!(read(NOTHING), None);
      assert_eq!(read(held("https://a")), None);
      let too_long = Parts {
         cap: 3,
         ..place("https://a")
      };
      assert_eq!(read(too_long), None);
      let endless = Parts {
         cap: LONGEST_URL + 1,
         len: LONGEST_URL + 1,
         ..place("https://a")
      };
      assert_eq!(read(endless), None);
   }

   #[test]
   fn only_the_row_of_the_action_goes() {
      let row = |action| {
         Row {
            action,
            label: action.to_string(),
            icon: None,
         }
      };
      locked(&ROWS).extend([row(1), row(2)]);
      HAS_ROWS.turn(true);
      removed(1);
      let left = |rows: &[Row]| rows.iter().map(|row| row.action).collect::<Vec<_>>();
      assert_eq!(left(&locked(&ROWS)), [2]);
      assert!(HAS_ROWS.is_on());
      removed(2);
      assert!(locked(&ROWS).is_empty() && !HAS_ROWS.is_on());
   }

   #[test]
   fn a_full_memory_starts_over() {
      let mut seen = Seen::none();
      let gif = |url: &str| Seen::none().find(url);
      for number in 0..Seen::MOST {
         let url = number.to_string();
         seen.add(&url, || gif(&url));
      }
      assert_eq!(seen.0.len(), Seen::MOST);
      seen.add("7", || gif("other"));
      assert_eq!(seen.0.len(), Seen::MOST);
      assert_eq!(seen.find("7").url, "7");
      seen.add("new", || gif("new"));
      assert_eq!(seen.0.len(), 1);
   }
}
