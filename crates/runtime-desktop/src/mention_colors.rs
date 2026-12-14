use std::{
   cell::Cell,
   collections::HashMap,
   sync::{
      Condvar,
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      mpsc,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::Decoration;
use phoenix_sigs::locate::mention_color::{
   ComposerMention,
   MemberGroup,
   member_group,
   composer_mention,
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
type PairFn = unsafe extern "C" fn(*mut u8, *const u8) -> *mut u8;
type UserMentionFn = unsafe extern "C" fn(
   *mut u8,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
) -> *mut u8;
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
static PAIR: OnceLock<PairFn> = OnceLock::new();
static USER_MENTION: OnceLock<UserMentionFn> = OnceLock::new();
static CACHE: LazyLock<Mutex<HashMap<u64, Entry>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static WORKER: OnceLock<mpsc::Sender<u64>> = OnceLock::new();
static SETTLED: Condvar = Condvar::new();
const HEADER_WAIT: Duration = Duration::from_millis(25);

thread_local! {
   static LAST: Cell<(usize, usize, usize)> = const { Cell::new((0, 0, 0)) };
   static COMPOSER_USER: Cell<u64> = const { Cell::new(0) };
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
   install_groups(image, ix);
   install_composer(image, ix);
}



type GroupFn =
   unsafe extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize) -> usize;
type ThemeFn = unsafe extern "C" fn(usize) -> usize;

static GROUP: OnceLock<GroupFn> = OnceLock::new();
static GROUP_LAYOUT: OnceLock<MemberGroup> = OnceLock::new();

fn install_groups(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let colors = match crate::located::get("mention_color::composer", || composer_mention(ix)) {
      Ok(found) => found.colors,
      Err(err) => {
         log::warn!("mention colors: member groups: {err}");
         return;
      },
   };
   let found = match crate::located::get("mention_color::member_header", || member_group(ix, colors)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("mention colors: member groups: {err}");
         return;
      },
   };
   let Some(original) = (unsafe {
      crate::hook::<GroupFn>(image, found.header, group_detour as *const () as usize, "mention colors: group hook failed")
   }) else {
      return;
   };
   let _ = GROUP.set(original);
   let _ = GROUP_LAYOUT.set(found);
   log::info!("mention colors: member groups hooked @ {:#x}", found.header);
}

unsafe fn header_slot(cx: usize) -> Option<*mut u32> {
   let layout = GROUP_LAYOUT.get()?;
   let theme = unsafe { std::mem::transmute::<usize, ThemeFn>(layout.theme)(cx) };
   if theme == 0 {
      return None;
   }
   let tag: usize = unsafe { read(theme, 0x10) };
   let base: usize = unsafe { read(theme, 0x18) };
   if base == 0 {
      return None;
   }
   let colors = match tag {
      0 => base,
      1 => base + 0x70,
      _ => base + 0x10,
   };
   Some((colors as isize + layout.slot) as *mut u32)
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn group_detour(
   title: usize,
   len: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
   a8: usize,
   a9: usize,
   a10: usize,
   a11: usize,
   cx: usize,
) -> usize {
   let original = GROUP.get().copied().expect("member group original");
   let role = (title != 0 && (1..=20).contains(&len))
      .then(|| unsafe { std::slice::from_raw_parts(title as *const u8, len) })
      .and_then(|bytes| std::str::from_utf8(bytes).ok())
      .and_then(|text| text.parse::<u64>().ok());
   let color = role.filter(|_| active()).and_then(color_now);
   let slot = color.and_then(|_| unsafe { header_slot(cx) });
   let (Some(color), Some(slot)) = (color, slot) else {
      return unsafe { original(title, len, a3, a4, a5, a6, a7, a8, a9, a10, a11, cx) };
   };
   unsafe {
      let saved = slot.read_unaligned();
      slot.write_unaligned(((color & 0x00FF_FFFF) << 8) | 0xFF);
      let result = original(title, len, a3, a4, a5, a6, a7, a8, a9, a10, a11, cx);
      slot.write_unaligned(saved);
      result
   }
}

fn install_composer(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found: ComposerMention = match crate::located::get("mention_color::composer", || composer_mention(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("mention colors: composer: {err}");
         return;
      },
   };
   let Some(pair) = (unsafe {
      crate::hook::<PairFn>(image, found.colors, pair_detour as *const () as usize, "mention colors: composer colors hook failed")
   }) else {
      return;
   };
   let _ = PAIR.set(pair);
   let Some(user) = (unsafe {
      crate::hook::<UserMentionFn>(image, found.user, user_mention_detour as *const () as usize, "mention colors: composer mention hook failed")
   }) else {
      return;
   };
   let _ = USER_MENTION.set(user);
   log::info!("mention colors: composer hooked @ {:#x}, colors @ {:#x}", found.user, found.colors);
}

fn redraw() {
   crate::accessories::redraw();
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
   redraw();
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
      SETTLED.notify_all();
      if changed {
         redraw();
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

fn color_now(id: u64) -> Option<u32> {
   if let Some(color) = color_of(id) {
      return Some(color);
   }
   let deadline = Instant::now() + HEADER_WAIT;
   let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
   loop {
      match cache.get(&id) {
         Some(Entry::Pending) => {},
         Some(Entry::Ready(color)) => return *color,
         None => return None,
      }
      let left = deadline.saturating_duration_since(Instant::now());
      if left.is_zero() {
         return None;
      }
      cache = SETTLED.wait_timeout(cache, left).unwrap_or_else(PoisonError::into_inner).0;
   }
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

fn convert(color: u32, context: *const u8) -> Option<[u8; 16]> {
   let rgb = RGB.get().copied()?;
   let mut converted = [0u32; 8];
   unsafe { rgb(converted.as_mut_ptr().cast(), context, 1, color & 0x00FF_FFFF) };
   (converted[0] != 0).then(|| {
      let mut hsla = [0u8; 16];
      unsafe { std::ptr::copy_nonoverlapping(converted.as_ptr().add(1).cast::<u8>(), hsla.as_mut_ptr(), 16) };
      hsla
   })
}

#[repr(C)]
struct PlainContext {
   strength: f32,
   pad:      u32,
   disabled: u8,
}

unsafe extern "C" fn user_mention_detour(
   out: *mut u8,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
   a8: usize,
   a9: usize,
   a10: usize,
   a11: usize,
) -> *mut u8 {
   let original = USER_MENTION.get().copied().expect("composer mention original");
   let previous = COMPOSER_USER.with(|user| user.replace(a2 as u64));
   let result = unsafe { original(out, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11) };
   COMPOSER_USER.with(|user| user.set(previous));
   result
}

unsafe extern "C" fn pair_detour(out: *mut u8, cx: *const u8) -> *mut u8 {
   let original = PAIR.get().copied().expect("composer colors original");
   let result = unsafe { original(out, cx) };
   let user = COMPOSER_USER.with(Cell::get);
   if user == 0 || out.is_null() || !active() {
      return result;
   }
   let context = PlainContext {
      strength: 1.0,
      pad:      0,
      disabled: 0,
   };
   if let Some(color) = color_of(user)
      && let Some(hsla) = convert(color, (&raw const context).cast())
   {
      unsafe {
         std::ptr::copy_nonoverlapping(hsla.as_ptr(), out, 16);
         let mut tint = hsla;
         tint[12..16].copy_from_slice(&0.2f32.to_le_bytes());
         std::ptr::copy_nonoverlapping(tint.as_ptr(), out.add(16), 16);
      }
   }
   result
}

unsafe extern "C" fn span_at_detour(out: *mut u8, model: *const u8, pos: usize) -> *mut u8 {
   let original = SPAN_AT.get().copied().expect("mention colors span original");
   LAST.with(|last| last.set((out as usize, model as usize, pos)));
   unsafe { original(out, model, pos) }
}
