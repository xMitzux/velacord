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
   ChosenGif,
   Denied,
   GifRow,
   IconChoice,
   LookOfRow,
};
use phoenix_sigs::locate::{
   favorite_media::tile::GifFields,
   gif_menu::{
      ENTRY_BYTES,
      GifMenu,
      ICON_BYTES,
      ItemOfGif,
      MENU_BYTES,
      ROW_BYTES,
   },
};

use crate::{
   context_menu,
   detour::{
      Original,
      X86_STUB,
      function_at,
      guarded,
   },
   gpui::{
      self,
      ClosureTable,
      RcParts,
      Scratch,
      TextRef,
   },
   host::{
      Parts,
      words_at,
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
   threads,
};

type OpenCall = unsafe extern "C" fn(menu: *mut u8, url: *const u8, app: usize) -> *mut u8;
type CopyCall = unsafe extern "C" fn(copy: *mut u8, gif: *const u8) -> *mut u8;
type NewItemCall = unsafe extern "C" fn(
   item: *mut u8,
   id: *const u8,
   id_length: usize,
   label: *const TextRef,
) -> *mut u8;
type AddIconCall = unsafe extern "C" fn(with: *mut u8, item: *mut u8, icon: *const u8) -> *mut u8;
type ListenCall = unsafe extern "C" fn(
   listening: *mut u8,
   entry: *mut u8,
   data: *mut RcParts,
   listener: *const ClosureTable,
) -> *mut u8;
type AddItemCall = unsafe extern "C" fn(longer: *mut u8, menu: *mut u8, item: *mut u8) -> *mut u8;

const LONGEST_URL: usize = 8 * 1024;
const MOST_ROWS: usize = 64;
const PICKER_CLOSES: Duration = Duration::from_millis(150);

static OPEN: Original<OpenCall> = Original::new();
static COPY: Original<CopyCall> = Original::new();
static MENU: OnceLock<GifMenu> = OnceLock::new();
static GIF: OnceLock<ItemOfGif> = OnceLock::new();
static ROWS: Mutex<Vec<Row>> = Mutex::new(Vec::new());
static HAS_ROWS: Flag = Flag::off();
static SEEN: Mutex<Seen> = Mutex::new(Seen::none());

static CLICK: ClosureTable = ClosureTable::owning::<Click>(clicked as *const c_void);

#[derive(Clone)]
pub struct Row {
   pub icon:   Option<String>,
   pub label:  String,
   pub action: u64,
}

impl Row {
   pub fn new(action: u64, look: &LookOfRow) -> Self {
      Self {
         icon: match &look.icon {
            Some(IconChoice::Mana(name)) => Some(name.clone()),
            _ => None,
         },
         label: look.label.clone(),
         action,
      }
   }
}

struct Click {
   gif:    Arc<ChosenGif>,
   action: u64,
}

struct Seen(BTreeMap<String, ChosenGif>);

impl Seen {
   const MOST: usize = 256;

   const fn none() -> Self {
      Self(BTreeMap::new())
   }

   fn add(&mut self, url: &str, gif: impl FnOnce() -> ChosenGif) {
      if self.0.contains_key(url) {
         return;
      }
      if self.0.len() >= Self::MOST {
         self.0.clear();
      }
      self.0.insert(url.to_owned(), gif());
   }

   fn find(&self, url: &str) -> ChosenGif {
      let unknown = || {
         ChosenGif {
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
   if !X86_STUB {
      return;
   }
   let found = match GIF_MENU.get(ix) {
      Ok(found) => *MENU.get_or_init(|| found),
      Err(err) => return log::warn!("trouble with the gif menu: {err}"),
   };
   if !unsafe { OPEN.at_entry(image, found.build, opened, "gif menu: can't follow it") } {
      return;
   }
   log::info!("gif menu: following it, {found:x?}");
   match GIF_ITEM.get(ix) {
      Ok(found) => {
         let gif = GIF.get_or_init(|| found);
         unsafe { COPY.at_entry(image, gif.copy, copied, "gif menu: can't follow copies") };
      },
      Err(err) => log::info!("gif menu: {err}, a press only knows the address"),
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
   rows.push(Row::new(action.id, &action.row));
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
   is_whole.then(|| unsafe { words_at(held.start(), held.len) })?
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
         ChosenGif {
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
         append_rows(menu, gif);
      });
   }
   made
}

fn append_rows(menu: *mut u8, gif: ChosenGif) {
   let gif = Arc::new(gif);
   let rows = locked(&ROWS).clone();
   for (place, row) in rows.into_iter().enumerate() {
      let click = Click {
         action: row.action,
         gif:    Arc::clone(&gif),
      };
      let Some(click) = gpui::new_rc_box(Box::new(click)) else {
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
   data: *mut RcParts,
   listener: &'static ClosureTable,
) {
   let Some(found) = MENU.get() else {
      return;
   };
   let new_item = function_at::<NewItemCall>(found.new_item);
   let listen = function_at::<ListenCall>(found.click.listen);
   let add_item = function_at::<AddItemCall>(found.push);

   let id = gpui::intern_str(id);
   let label = TextRef::from_str(label);
   let mut item = Scratch::<ROW_BYTES>::zeroed();
   unsafe { new_item(item.as_mut_ptr(), id.as_ptr(), id.len(), &raw const label) };
   if let Some(icon) = context_menu::match_icon(icon) {
      item = unsafe { put_icon_on(found, item, icon) };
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

unsafe fn put_icon_on(
   found: &GifMenu,
   mut item: Scratch<ROW_BYTES>,
   icon: u16,
) -> Scratch<ROW_BYTES> {
   let mut picture = Scratch::<ICON_BYTES>::zeroed();
   picture.put(0, found.icon.tag);
   picture.put(found.icon.id, icon);
   Scratch::built(|with| {
      let add_icon = function_at::<AddIconCall>(found.icon.add);
      unsafe { add_icon(with.cast(), item.as_mut_ptr(), picture.as_ptr()) };
      with
   })
}

unsafe extern "C" fn clicked(
   kept: *const *const Click,
   _: *const c_void,
   window: *mut c_void,
   app: *mut c_void,
) {
   let Click { action, gif } = unsafe { &*kept.read() };
   let (action, gif) = (*action, ChosenGif::clone(gif));
   let tell = move || phoenix_runtime::wasm_gif_press(action, gif);
   unsafe { after_closing("gif", b"g", [window, app], tell) };
}

pub unsafe fn after_closing(
   menu: &str,
   key: &'static [u8; 1],
   [window, app]: [*mut c_void; 2],
   tell: impl FnOnce() + Send + 'static,
) {
   if !unsafe { close_picker(window, app, key) } {
      return tell();
   }
   let started = threads::spawn(&format!("velacord-{menu}-press"), move || {
      thread::sleep(PICKER_CLOSES);
      tell();
   });
   if let Err(err) = started {
      log::warn!("{menu} menu: its thread didn't start: {err}");
   }
}

#[cfg(any(x86_desktop, target_os = "macos"))]
unsafe fn close_picker(window: *mut c_void, app: *mut c_void, key: &'static [u8; 1]) -> bool {
   unsafe { crate::window_keys::press(window, app, key) }
}

#[cfg(not(any(x86_desktop, target_os = "macos")))]
const unsafe fn close_picker(_: *mut c_void, _: *mut c_void, _: &[u8; 1]) -> bool {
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
