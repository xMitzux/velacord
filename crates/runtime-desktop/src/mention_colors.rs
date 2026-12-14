use std::{
   cell::Cell,
   collections::HashMap,
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      mpsc,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::Decoration;
use phoenix_sigs::locate::mention_color::{
   LINK_BYTES,
   LINK_ID,
   LINK_TAG,
   LINKS_LEN,
   LINKS_PTR,
   MentionColor,
   USER_LINK,
   mention_color,
};

use crate::cache::batch;

type ColorFn = unsafe extern "C" fn(*mut u8, *const u8, *const u8, *const u8, *const u8) -> *mut u8;
type SpanAtFn = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
type RgbFn = unsafe extern "C" fn(*mut u8, *const u8, u32, u32) -> *mut u8;

const MAX_ENTRIES: usize = 8192;
const MAX_LINKS: usize = 4096;

#[derive(Clone, Copy)]
enum Entry {
   Pending,
   Ready(Option<u32>),
}

static ORIGINAL: OnceLock<ColorFn> = OnceLock::new();
static SPAN_AT: OnceLock<SpanAtFn> = OnceLock::new();
static RGB: OnceLock<RgbFn> = OnceLock::new();
static LAYOUT: OnceLock<MentionColor> = OnceLock::new();
static CACHE: LazyLock<Mutex<HashMap<u64, Entry>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static WORKER: OnceLock<mpsc::Sender<u64>> = OnceLock::new();

thread_local! {
   static LAST: Cell<(usize, usize, usize)> = const { Cell::new((0, 0, 0)) };
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("mention_color::text_color", || mention_color(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("mention colors: {err}");
         return;
      },
   };
   let Some(span_at) = (unsafe {
      crate::hook::<SpanAtFn>(
         image,
         found.span_at,
         span_at_detour as *const () as usize,
         "mention colors: span hook failed",
      )
   }) else {
      return;
   };
   let _ = SPAN_AT.set(span_at);
   let Some(original) = (unsafe {
      crate::hook::<ColorFn>(
         image,
         found.func,
         detour as *const () as usize,
         "mention colors: hook failed",
      )
   }) else {
      return;
   };
   let _ = ORIGINAL.set(original);
   let _ = RGB.set(unsafe { std::mem::transmute::<usize, RgbFn>(found.rgb) });
   let _ = LAYOUT.set(found);
   log::info!("mention colors: hooked @ {:#x}, spans @ {:#x}", found.func, found.span_at);
}

fn active() -> bool {
   phoenix_runtime::wasm_decorates(Decoration::MentionName)
}

pub fn redecorate(user: Option<u64>) {
   {
      let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
      match user {
         Some(user) => {
            cache.remove(&user);
         },
         None => cache.clear(),
      }
   }
   crate::accessories::redraw();
}

fn worker() -> Option<&'static mpsc::Sender<u64>> {
   if let Some(tx) = WORKER.get() {
      return Some(tx);
   }
   let (tx, rx) = mpsc::channel::<u64>();
   let spawned = std::thread::Builder::new()
      .name("velacord-mention-colors".to_owned())
      .spawn(move || render_requests(&rx));
   if let Err(err) = spawned {
      log::warn!("mention colors: no thread to render on: {err}");
      return None;
   }
   let _ = WORKER.set(tx);
   WORKER.get()
}

fn render_requests(rx: &mpsc::Receiver<u64>) {
   while let Ok(user) = rx.recv() {
      let mut changed = false;
      for user in batch(user, rx) {
         if !active() {
            break;
         }
         let color = phoenix_runtime::wasm_decorate(Decoration::MentionName, user)
            .iter()
            .find_map(|rendered| rendered.tint);
         let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
         if matches!(cache.get(&user), Some(Entry::Pending)) {
            cache.insert(user, Entry::Ready(color));
            changed |= color.is_some();
         }
      }
      if changed {
         crate::accessories::redraw();
      }
   }
}

fn color_of(user: u64) -> Option<u32> {
   let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
   match cache.get(&user) {
      Some(Entry::Ready(color)) => return *color,
      Some(Entry::Pending) => return None,
      None => {},
   }
   if cache.len() >= MAX_ENTRIES {
      cache.clear();
   }
   cache.insert(user, Entry::Pending);
   drop(cache);
   if let Some(tx) = worker() {
      let _ = tx.send(user);
   }
   None
}

unsafe fn read<T: Copy>(base: usize, offset: usize) -> T {
   unsafe { ((base + offset) as *const T).read_unaligned() }
}

unsafe fn mentioned_user(model: usize, pos: usize) -> Option<u64> {
   let list: usize = unsafe { read(model, LINKS_PTR) };
   let len: usize = unsafe { read(model, LINKS_LEN) };
   if list == 0 || len > MAX_LINKS {
      return None;
   }
   (0..len).find_map(|index| {
      let link = list + index * LINK_BYTES;
      let start: usize = unsafe { read(link, 0) };
      let end: usize = unsafe { read(link, 8) };
      let tag: u32 = unsafe { read(link, LINK_TAG) };
      (start <= pos && pos < end && tag == USER_LINK).then(|| unsafe { read::<u64>(link, LINK_ID) })
   })
}

unsafe extern "C" fn detour(
   out: *mut u8,
   theme: *const u8,
   context: *const u8,
   fallback: *const u8,
   span: *const u8,
) -> *mut u8 {
   let original = ORIGINAL.get().copied().expect("mention colors original");
   let result = unsafe { original(out, theme, context, fallback, span) };
   let (last, model, pos) = LAST.with(Cell::get);
   if out.is_null() || span.is_null() || last != span as usize || model == 0 || !active() {
      return result;
   }
   let Some(layout) = LAYOUT.get() else {
      return result;
   };
   let kind: u32 = unsafe { read(span as usize, layout.kind.unsigned_abs()) };
   if kind == u32::MAX {
      return result;
   }
   let Some(user) = (unsafe { mentioned_user(model, pos) }) else {
      return result;
   };
   let Some(color) = color_of(user) else {
      return result;
   };
   let Some(rgb) = RGB.get().copied() else {
      return result;
   };
   let mut converted = [0u32; 8];
   unsafe {
      rgb(converted.as_mut_ptr().cast(), context, 1, color & 0x00FF_FFFF);
      if converted[0] != 0 {
         std::ptr::copy_nonoverlapping(converted.as_ptr().add(1).cast::<u8>(), out, 16);
      }
   }
   result
}

unsafe extern "C" fn span_at_detour(out: *mut u8, model: *const u8, pos: usize) -> *mut u8 {
   let original = SPAN_AT.get().copied().expect("mention colors span original");
   LAST.with(|last| last.set((out as usize, model as usize, pos)));
   unsafe { original(out, model, pos) }
}
