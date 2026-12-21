use std::{
   collections::HashMap,
   ffi::c_void,
   ptr,
   sync::{
      Arc,
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      RwLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   IconSpec,
   PickedGif,
   UiRefusal,
   WasmGifAction,
};
use phoenix_sigs::locate::gif_menu::{
   ENTRY_CAP,
   GifItem,
   GifMenu,
   ICON_CAP,
   ITEM_CAP,
   MENU_CAP,
};

use crate::{
   context_menu,
   gpui::{
      self,
      RcFnVtbl,
      RcInner,
      Scratch,
      SharedString,
   },
};

type BuildFn = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
type CloneFn = unsafe extern "C" fn(*mut u8, *const u8) -> *mut u8;
type ItemNewFn = unsafe extern "C" fn(*mut u8, *const u8, usize, *const SharedString) -> *mut u8;
type WithIconFn = unsafe extern "C" fn(*mut u8, *mut u8, *const u8) -> *mut u8;
type OnClickFn = unsafe extern "C" fn(*mut u8, *mut u8, *mut RcInner, *const RcFnVtbl) -> *mut u8;
type PushFn = unsafe extern "C" fn(*mut u8, *mut u8, *mut u8) -> *mut u8;

struct Menu {
   found:     GifMenu,
   item_new:  ItemNewFn,
   with_icon: WithIconFn,
   on_click:  OnClickFn,
   push:      PushFn,
}

#[derive(Clone)]
struct Row {
   action: u64,
   label:  String,
   icon:   Option<String>,
}

struct Click {
   action: u64,
   gif:    Arc<PickedGif>,
}

static MENU: OnceLock<Menu> = OnceLock::new();
static BUILD: OnceLock<BuildFn> = OnceLock::new();
static CLONE: OnceLock<CloneFn> = OnceLock::new();
static ITEM: OnceLock<GifItem> = OnceLock::new();
static ROWS: RwLock<Vec<Row>> = RwLock::new(Vec::new());
static ACTIVE: AtomicBool = AtomicBool::new(false);
static SEEN: LazyLock<Mutex<HashMap<Vec<u8>, PickedGif>>> = LazyLock::new(Mutex::default);

static CLICK_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: drop_click as *const c_void,
   size:          size_of::<u64>(),
   align:         align_of::<u64>(),
   call_once:     pressed as *const c_void,
   call_mut:      pressed as *const c_void,
   call:          pressed as *const c_void,
   extra:         ptr::null(),
};

const MAX_TEXT: usize = 8 * 1024;
const MAX_SEEN: usize = 256;

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   if !crate::X86_CODE {
      return;
   }
   let found = match crate::located::GIF_MENU.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("gif menu: {err}");
         return;
      },
   };
   let menu = unsafe {
      Menu {
         found,
         item_new: std::mem::transmute::<usize, ItemNewFn>(found.item_new),
         with_icon: std::mem::transmute::<usize, WithIconFn>(found.with_icon),
         on_click: std::mem::transmute::<usize, OnClickFn>(found.on_click),
         push: std::mem::transmute::<usize, PushFn>(found.push),
      }
   };
   let _ = MENU.set(menu);
   let Some(orig) = (unsafe {
      crate::hook::<BuildFn>(
         image,
         found.build,
         build as *const () as usize,
         "gif menu: hook failed",
      )
   }) else {
      return;
   };
   let _ = BUILD.set(orig);
   log::info!("gif menu: hooked {found:x?}");
   install_item(image, ix);
}

fn install_item(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let item = match crate::located::GIF_ITEM.get(ix) {
      Ok(item) => item,
      Err(err) => {
         log::info!("gif menu: {err}, presses carry only the url");
         return;
      },
   };
   let _ = ITEM.set(item);
   if let Some(orig) = unsafe {
      crate::hook::<CloneFn>(
         image,
         item.clone,
         clone_item as *const () as usize,
         "gif menu: clone hook failed",
      )
   } {
      let _ = CLONE.set(orig);
   }
}

pub fn added(action: &WasmGifAction) -> Result<(), UiRefusal> {
   if BUILD.get().is_none() || !gpui::located() {
      return Err(UiRefusal::NotFoundInThisBuild);
   }
   let icon = match &action.row.icon {
      Some(IconSpec::Mana(name)) => Some(name.clone()),
      Some(IconSpec::Svg(_) | IconSpec::Url(_)) | None => None,
   };
   let mut rows = ROWS.write().unwrap_or_else(PoisonError::into_inner);
   if rows.len() >= 64 {
      return Err(UiRefusal::Failed);
   }
   ACTIVE.store(true, Ordering::Release);
   rows.push(Row {
      action: action.id,
      label: action.row.label.clone(),
      icon,
   });
   drop(rows);
   Ok(())
}

pub fn removed(action: u64) {
   let mut rows = ROWS.write().unwrap_or_else(PoisonError::into_inner);
   rows.retain(|row| row.action != action);
   ACTIVE.store(!rows.is_empty(), Ordering::Release);
}

unsafe extern "C" fn build(out: *mut u8, url: *const u8, app: usize) -> *mut u8 {
   let wanted = ACTIVE.load(Ordering::Acquire) && !url.is_null() && !out.is_null();
   let url_text = wanted.then(|| unsafe { text_at(url) }).flatten();
   let ret = unsafe { BUILD.wait()(out, url, app) };
   if let Some(url) = url_text
      && ready()
   {
      let _ = std::panic::catch_unwind(|| append(out, &url));
   }
   ret
}

fn append(out: *mut u8, url: &str) {
   let rows = ROWS.read().map_or_else(|_| Vec::new(), |rows| rows.clone());
   let gif = Arc::new(picked(url));
   for (slot, row) in rows.iter().enumerate() {
      let click = Box::new(Click {
         action: row.action,
         gif:    Arc::clone(&gif),
      });
      let Some(rc) = gpui::alloc_rc_box(click) else {
         return;
      };
      let id = format!("velacord-gif-action-{slot}");
      push_row(out, &id, &row.label, row.icon.as_deref(), rc, &CLICK_VTBL);
   }
}

pub fn ready() -> bool {
   MENU.get().is_some()
}

pub fn push_row(
   out: *mut u8,
   id: &str,
   label: &str,
   icon: Option<&str>,
   rc: *mut RcInner,
   vtbl: &'static RcFnVtbl,
) {
   let Some(menu) = MENU.get() else {
      return;
   };
   let found = &menu.found;
   let label = SharedString::from_str(label);
   let id = gpui::intern_str(id);
   let mut item = Scratch::<ITEM_CAP>::zeroed();
   unsafe {
      (menu.item_new)(item.as_mut_ptr(), id.as_ptr(), id.len(), &raw const label);
      if let Some(icon) = context_menu::map_icon(icon) {
         let mut spec = Scratch::<ICON_CAP>::zeroed();
         spec.put(0, found.icon_tag);
         spec.put(found.icon, icon);
         let mut next = Scratch::<ITEM_CAP>::zeroed();
         (menu.with_icon)(next.as_mut_ptr(), item.as_mut_ptr(), spec.as_ptr());
         item = next;
      }
      let mut entry = Scratch::<ENTRY_CAP>::zeroed();
      (menu.on_click)(
         entry.as_mut_ptr(),
         item.as_mut_ptr().add(found.entry),
         rc,
         vtbl,
      );
      ptr::copy_nonoverlapping(
         entry.as_ptr(),
         item.as_mut_ptr().add(found.entry),
         found.entry_size,
      );
      let mut moved = Scratch::<MENU_CAP>::zeroed();
      (menu.push)(moved.as_mut_ptr(), out, item.as_mut_ptr());
      ptr::copy_nonoverlapping(moved.as_ptr(), out, found.menu_size);
   }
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
   let (action, gif) = (click.action, (*click.gif).clone());
   #[cfg(any(x86_desktop, target_os = "macos"))]
   let closed = unsafe { crate::gpui_shortcuts::press(window, app, b"g") };
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   let closed = {
      let _ = (window, app);
      false
   };
   if !closed {
      phoenix_runtime::wasm_gif_press(action, gif);
      return;
   }
   let spawned = std::thread::Builder::new()
      .name("velacord-gif-press".to_owned())
      .spawn(move || {
         std::thread::sleep(std::time::Duration::from_millis(150));
         phoenix_runtime::wasm_gif_press(action, gif);
      });
   if let Err(err) = spawned {
      log::warn!("gif menu: starting the press thread: {err}");
   }
}

fn picked(url: &str) -> PickedGif {
   SEEN
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .get(url.as_bytes())
      .cloned()
      .unwrap_or_else(|| {
         PickedGif {
            url:    url.to_owned(),
            src:    None,
            width:  0,
            height: 0,
         }
      })
}

unsafe extern "C" fn clone_item(out: *mut u8, item: *const u8) -> *mut u8 {
   let ret = unsafe { CLONE.wait()(out, item) };
   if ACTIVE.load(Ordering::Relaxed)
      && !item.is_null()
      && let Some(layout) = ITEM.get()
   {
      let _ = std::panic::catch_unwind(|| unsafe { remember(layout, item) });
   }
   ret
}

unsafe fn remember(layout: &GifItem, item: *const u8) {
   let Some(url) = (unsafe { bytes_at(item.add(layout.url)) }) else {
      return;
   };
   let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
   if seen.contains_key(url) {
      return;
   }
   if seen.len() >= MAX_SEEN {
      seen.clear();
   }
   let (src, width, height) = unsafe {
      (
         text_at(item.add(layout.gif_src)).or_else(|| text_at(item.add(layout.src))),
         item.add(layout.width).cast::<u32>().read_unaligned(),
         item.add(layout.height).cast::<u32>().read_unaligned(),
      )
   };
   seen.insert(url.to_vec(), PickedGif {
      url: String::from_utf8_lossy(url).into_owned(),
      src,
      width,
      height,
   });
}

const unsafe fn bytes_at<'a>(field: *const u8) -> Option<&'a [u8]> {
   let (capacity, data, len) = unsafe {
      (
         field.cast::<usize>().read_unaligned(),
         field.add(8).cast::<*const u8>().read_unaligned(),
         field.add(16).cast::<usize>().read_unaligned(),
      )
   };
   if data.is_null() || len > capacity || len > MAX_TEXT || len == 0 {
      return None;
   }
   Some(unsafe { std::slice::from_raw_parts(data, len) })
}

unsafe fn text_at(field: *const u8) -> Option<String> {
   unsafe { bytes_at(field) }.map(|bytes| String::from_utf8_lossy(bytes).into_owned())
}
