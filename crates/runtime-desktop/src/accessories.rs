use std::{
   ffi::c_void,
   ptr,
   sync::{
      Arc,
      LazyLock,
      OnceLock,
      RwLock,
      atomic::{
         AtomicBool,
         AtomicUsize,
         Ordering,
      },
      mpsc,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::js::Engine;
use phoenix_runtime::{
   Decoration,
   Glyph,
   Piece,
   Rendered,
};
use phoenix_sigs::locate::{
   message,
   settings,
};
use phoenix_themes::Color;

use crate::{
   cache::{
      BoundedCache,
      batch,
   },
   double_click,
   gpui::{
      self,
      RawAnyElement,
   },
};


type OptimisticDeleteFn = unsafe extern "C" fn(
   a0: u64,
   a1: u64,
   a2: u64,
   a3: u64,
   a4: u64,
   a5: u64,
   a6: u64,
   a7: u64,
   a8: u64,
) -> u64;

type BuildMessageBodyFn = unsafe extern "C" fn(
   msg: *const c_void,
   config: *mut c_void,
   a2: u64,
   a3: u64,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut c_void;

type RenderRowFn = unsafe extern "C" fn(
   sret: *mut RawAnyElement,
   row: *const c_void,
   a2: usize,
   a3: usize,
   s0: usize,
   s1: usize,
   s2: usize,
   s3: usize,
   s4: usize,
   s5: usize,
   s6: usize,
   #[cfg(not(windows))] f0: f32,
) -> *mut RawAnyElement;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenderedAccessory {
   pub priority:   i32,
   pub text:       String,
   pub color:      Option<u32>,
   pub tint:       Option<u32>,
   pub text_color: Option<u32>,
   pub icons:      Vec<gpui::Icon>,
   pub side:       Side,
   pub header:     bool,
   pub above:      bool,
   pub markup:     Option<Arc<crate::markup::Prepared>>,
   pub pieces:     Vec<gpui::Piece>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
   #[default]
   Start,
   Leading,
   End,
}

const MOST_PIECES: usize = 64;

impl RenderedAccessory {
   pub fn from_wasm(rendered: &Rendered, side: Side) -> Self {
      Self {
         priority: rendered.priority,
         text: rendered.text(),
         color: rendered.color(),
         tint: rendered.tint,
         text_color: None,
         icons: rendered.icons().take(8).filter_map(icon_of).collect(),
         side,
         header: false,
         above: false,
         markup: None,
         pieces: if rendered.pieces.iter().any(|piece| !piece.icons.is_empty()) && rendered.pieces.len() > 1 {
            rendered.pieces.iter().take(MOST_PIECES).map(Self::piece_of).collect()
         } else {
            Vec::new()
         },
      }
   }

   fn of_message(decoration: Decoration, rendered: &Rendered, message_id: u64) -> Self {
      match decoration {
         Decoration::MessageText => {
            Self {
               priority: rendered.priority,
               text_color: rendered.tint,
               ..Self::default()
            }
         },
         _ => {
            Self {
               header: decoration == Decoration::MessageHeader,
               above: decoration == Decoration::MessageContentAbove,
               markup: matches!(decoration, Decoration::MessageContentMarkup | Decoration::MessageContentAbove)
                  .then(|| crate::markup::prepare(&rendered.text(), message_id))
                  .flatten(),
               ..Self::from_wasm(rendered, Side::Start)
            }
         },
      }
   }

   pub fn piece_of(piece: &Piece) -> gpui::Piece {
      gpui::Piece {
         text:  piece.text.clone(),
         color: piece.color,
         icons: piece.icons.iter().take(8).filter_map(icon_of).collect(),
      }
   }

   fn is_above(&self) -> bool {
      self.above && !(self.text.is_empty() && self.pieces.is_empty())
   }

   fn line(self) -> gpui::Line {
      gpui::Line {
         text:   self.text,
         color:  self.color,
         markup: self.markup,
         pieces: self.pieces,
      }
   }

   pub fn piece(&self) -> gpui::Piece {
      gpui::Piece {
         text:  self.text.clone(),
         color: self.color,
         icons: self.icons.clone(),
      }
   }
}

pub fn mark_piece(mark: &phoenix_runtime::lists::ListMark) -> gpui::Piece {
   gpui::Piece {
      text:  mark.text.clone(),
      color: mark.color,
      icons: Vec::new(),
   }
}

pub fn mark_item(mark: &phoenix_runtime::lists::ListMark) -> RenderedAccessory {
   RenderedAccessory {
      priority: i32::MAX,
      text: mark.text.clone(),
      color: mark.color,
      ..RenderedAccessory::default()
   }
}

const AVATAR_CORNER: u8 = 4;

fn icon_of(glyph: &Glyph) -> Option<gpui::Icon> {
   const MAX_FRAMES: usize = 60;
   let frames = glyph
      .frames
      .iter()
      .take(MAX_FRAMES)
      .map(|svg| crate::icons::register(svg))
      .collect::<Option<std::sync::Arc<[_]>>>()
      .filter(|frames| !frames.is_empty())?;
   Some(gpui::Icon {
      frames,
      frame_ms: glyph.frame_ms.clamp(16, 10_000),
      color: glyph.color,
      uri: glyph.uri.as_deref().map(std::sync::Arc::from),
      radius: if glyph.uri.as_deref().is_some_and(|uri| uri.contains("/avatars/")) { AVATAR_CORNER } else { 0 },
      tip: glyph.tip.as_deref().map(std::sync::Arc::from),
   })
}

#[derive(PartialEq, Eq)]
enum CacheEntry {
   Old(Vec<RenderedAccessory>),
   Pending(Vec<RenderedAccessory>),
   Partial(Vec<RenderedAccessory>),
   Ready(Vec<RenderedAccessory>),
}

impl CacheEntry {
   fn shown(&self) -> &[RenderedAccessory] {
      match self {
         Self::Old(items) | Self::Pending(items) | Self::Partial(items) | Self::Ready(items) => items,
      }
   }
   fn into_shown(self) -> Vec<RenderedAccessory> {
      match self {
         Self::Old(items) | Self::Pending(items) | Self::Partial(items) | Self::Ready(items) => items,
      }
   }
}

fn ask_old_again(map: &mut BoundedCache<CacheEntry>, message_id: u64) -> bool {
   let Some(CacheEntry::Old(shown)) = map.get(message_id) else {
      return false;
   };
   let shown = shown.clone();
   map.insert(message_id, CacheEntry::Pending(shown));
   true
}

static ORIG_RENDER_ROW: OnceLock<RenderRowFn> = OnceLock::new();
static RENDER_ARGS: OnceLock<phoenix_sigs::locate::gpui::RenderArgs> = OnceLock::new();
static ORIG_BUILD_BODY: OnceLock<BuildMessageBodyFn> = OnceLock::new();
static ORIG_OPT_DELETE: [OnceLock<(OptimisticDeleteFn, settings::DeleteIds)>; MAX_DELETES] =
   [const { OnceLock::new() }; MAX_DELETES];
static MSG_ID_OFFSET: AtomicUsize = AtomicUsize::new(0);
static ROW_RC: AtomicUsize = AtomicUsize::new(0);
static ROW_VALUE: AtomicUsize = AtomicUsize::new(0);
static BODY_MSG_ID_OFFSET: AtomicUsize = AtomicUsize::new(0);
static ROW_COLORS_OFFSET: AtomicUsize = AtomicUsize::new(0);
static WRAPS_ROWS: AtomicBool = AtomicBool::new(false);
static BLURRED: std::sync::Mutex<std::collections::BTreeSet<u64>> =
   std::sync::Mutex::new(std::collections::BTreeSet::new());
const PICK_BLUR_PX: f32 = 10.0;

pub fn set_blurred(message: u64, blurred: bool) {
   let changed = {
      let mut set = BLURRED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
      if blurred { set.insert(message) } else { set.remove(&message) }
   };
   if changed {
      redraw();
   }
}

fn blurred(message: u64) -> bool {
   BLURRED
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .contains(&message)
}

#[cfg(x86_desktop)]
fn blur_row(sret: *mut RawAnyElement) {
   let row = unsafe { std::ptr::read(sret) };
   let out = crate::blur::blur_any(row, PICK_BLUR_PX).unwrap_or_else(|row| row);
   unsafe { std::ptr::write(sret, out) };
}

#[cfg(not(x86_desktop))]
const fn blur_row(_sret: *mut RawAnyElement) {}

fn wraps_rows(row: &phoenix_sigs::locate::message::MessageRow) -> bool {
   if !row.any_element {
      log::warn!(
         "desktop accessories: this build's row render returns no AnyElement, so rows get no \
          accessories or double clicks"
      );
   }
   row.any_element
}
static ACTIVE_COUNT: AtomicUsize = AtomicUsize::new(0);

pub fn active() -> bool {
   ACTIVE_COUNT.load(Ordering::Relaxed) > 0 || wasm_active()
}

const MESSAGE_PLACES: [Decoration; 5] = [
   Decoration::MessageContentAbove,
   Decoration::MessageContent,
   Decoration::MessageHeader,
   Decoration::MessageContentMarkup,
   Decoration::MessageText,
];

fn wasm_active() -> bool {
   MESSAGE_PLACES
      .into_iter()
      .any(phoenix_runtime::wasm_decorates)
}

pub fn redecorate(message_id: Option<u64>) {
   let active = active();
   let (Some(id), true) = (message_id, active) else {
      if let Ok(mut map) = CACHE.write() {
         match message_id {
            Some(id) => {
               let _ = map.remove(id);
            },
            None if active => map.change(|entry| CacheEntry::Old(entry.into_shown())),
            None => map.clear(),
         }
      }
      redraw();
      return;
   };
   let queued = CACHE.write().is_ok_and(|mut map| {
      let Some(shown) = map.get(id).map(|entry| entry.shown().to_vec()) else {
         return false;
      };
      map.insert(id, CacheEntry::Pending(shown));
      true
   });
   if queued {
      let _ = ensure_worker().send(id);
   }
}
static CACHE: LazyLock<RwLock<BoundedCache<CacheEntry>>> =
   LazyLock::new(|| RwLock::new(BoundedCache::new(MAX_CACHE_ENTRIES)));
static WORKER_TX: OnceLock<mpsc::Sender<u64>> = OnceLock::new();

const MAX_CACHE_ENTRIES: usize = 2048;

pub fn set_active_count(count: usize) {
   ACTIVE_COUNT.store(count, Ordering::Release);
   if count > 0 {
      ensure_worker();
   }
}

pub fn clear_cache() {
   SLOW.store(false, Ordering::Relaxed);
   if let Ok(mut map) = CACHE.write() {
      map.clear();
   }
}

pub fn begin_render(message_id: u64) -> Option<u64> {
   let mut map = CACHE.write().ok()?;
   let shown = map.get(message_id).map_or_else(Vec::new, |entry| entry.shown().to_vec());
   map.insert(message_id, CacheEntry::Pending(shown));
   map.revision(message_id)
}

fn publish(message_id: u64, items: Vec<RenderedAccessory>, revision: u64) -> bool {
   let wasm_after = wasm_active();
   let changed = CACHE.write().is_ok_and(|mut map| {
      if !matches!(map.get(message_id), Some(CacheEntry::Pending(_))) {
         return false;
      }
      let entry = settled(items, wasm_after);
      let previous = map.replace_at(message_id, revision, entry);
      previous.is_some_and(|old| Some(&old) != map.get(message_id))
   });
   if changed && wasm_after {
      let _ = ensure_worker().send(message_id);
   }
   changed
}

fn settled(mut items: Vec<RenderedAccessory>, wasm_after: bool) -> CacheEntry {
   items.sort_by_key(|a| a.priority);
   if wasm_after { CacheEntry::Partial(items) } else { CacheEntry::Ready(items) }
}

pub fn set_rendered(message_id: u64, items: Vec<RenderedAccessory>, revision: u64) {
   if publish(message_id, items, revision) {
      redraw();
   }
}

pub fn is_current(message_id: u64, revision: u64) -> bool {
   CACHE
      .read()
      .is_ok_and(|map| map.revision(message_id) == Some(revision))
}

pub fn add_resolved(
   message_id: u64,
   item: RenderedAccessory,
   revision: u64,
   sync: impl FnOnce() -> Vec<RenderedAccessory>,
) {
   let pending = CACHE
      .read()
      .is_ok_and(|map| matches!(map.get(message_id), Some(CacheEntry::Pending(_))));
   let sync = if pending { sync() } else { Vec::new() };
   let wasm_after = pending && wasm_active();
   let changed = CACHE.write().is_ok_and(|mut map| {
      let (mut items, partial) = match map.get(message_id) {
         Some(CacheEntry::Ready(items)) => (items.clone(), false),
         Some(CacheEntry::Partial(items)) => (items.clone(), true),
         Some(CacheEntry::Pending(_)) => (sync, wasm_after),
         Some(CacheEntry::Old(_)) | None => return false,
      };
      items.push(item);
      map.replace_at(message_id, revision, settled(items, partial))
         .is_some()
   });
   if changed && wasm_after {
      let _ = ensure_worker().send(message_id);
   }
   if changed {
      redraw();
   }
}

fn complete(message_id: u64, items: Vec<RenderedAccessory>, revision: u64) -> bool {
   CACHE.write().is_ok_and(|mut map| {
      let items = match map.get(message_id) {
         Some(CacheEntry::Pending(_)) => items,
         Some(CacheEntry::Partial(js)) => js.iter().cloned().chain(items).collect(),
         _ => return false,
      };
      let previous = map.replace_at(message_id, revision, settled(items, false));
      previous.is_some_and(|old| map.get(message_id).is_some_and(|new| old.shown() != new.shown()))
   })
}

fn ensure_worker() -> &'static mpsc::Sender<u64> {
   WORKER_TX.get_or_init(|| {
      let (tx, rx) = mpsc::channel::<u64>();
      let _ = std::thread::Builder::new()
         .name("velacord-msg-acc".to_owned())
         .spawn(move || {
            while let Ok(id) = rx.recv() {
               let mut any_visible = false;
               for mid in batch(id, &rx) {
                  if !active() {
                     break;
                  }
                  let Some((revision, partial)) = CACHE.read().ok().and_then(|map| {
                     let partial = match map.get(mid)? {
                        CacheEntry::Pending(_) => false,
                        CacheEntry::Partial(_) => true,
                        CacheEntry::Old(_) | CacheEntry::Ready(_) => return None,
                     };
                     Some((map.revision(mid)?, partial))
                  }) else {
                     continue;
                  };
                  let mut items = if partial {
                     Vec::new()
                  } else {
                     phoenix_runtime::engine().map_or_default(|engine| {
                        crate::js::ui::render_accessories(&engine, mid, revision)
                     })
                  };
                  for decoration in MESSAGE_PLACES {
                     items.extend(
                        phoenix_runtime::wasm_decorate(decoration, mid)
                           .iter()
                           .map(|rendered| RenderedAccessory::of_message(decoration, rendered, mid)),
                     );
                  }
                  any_visible |= complete(mid, items, revision);
               }
               if any_visible {
                  redraw();
               }
            }
         });
      tx
   })
}

fn lookup_cached(message_id: u64, render: RenderContext) -> Option<Vec<RenderedAccessory>> {
   let in_header = crate::headers::has_header(message_id);
   let cached = || {
      let items = CACHE
         .read()
         .ok()?
         .get(message_id)?
         .shown()
         .iter()
         .filter(|item| !(in_header && item.header))
         .cloned()
         .collect::<Vec<_>>();
      (!items.is_empty()).then_some(items)
   };
   let (known, old) = CACHE.read().map_or((false, false), |map| {
      let entry = map.get(message_id);
      (entry.is_some(), matches!(entry, Some(CacheEntry::Old(_))))
   });
   if old && CACHE.write().is_ok_and(|mut map| ask_old_again(&mut map, message_id)) {
      let _ = ensure_worker().send(message_id);
   }
   if known {
      return cached();
   }
   let revision = CACHE.write().ok().and_then(|mut map| {
      if map.contains_key(message_id) {
         return None;
      }
      map.insert(message_id, CacheEntry::Pending(Vec::new()));
      map.revision(message_id)
   })?;
   let Some(items) = render_now(&SLOW, |engine| {
      crate::js::ui::render_accessories(engine, message_id, revision)
   }) else {
      let _ = ensure_worker().send(message_id);
      return None;
   };
   let recolors = items
      .iter()
      .any(|item| item.tint.is_some() || item.text_color.is_some());
   if publish(message_id, items, revision) && recolors {
      render.redraw_tint();
   }
   cached()
}

static SLOW: AtomicBool = AtomicBool::new(false);

pub fn render_now<T>(slow: &AtomicBool, render: impl FnOnce(&Engine) -> T) -> Option<T> {
   if slow.load(Ordering::Relaxed) {
      return None;
   }
   let engine = phoenix_runtime::try_engine()?;
   let started = Instant::now();
   let out = render(&engine);
   drop(engine);
   let took = started.elapsed();
   if took > INLINE_BUDGET && !slow.swap(true, Ordering::Relaxed) {
      log::warn!("desktop decorations: a render took {took:?}, rendering off the UI thread");
   }
   Some(out)
}

const INLINE_BUDGET: Duration = Duration::from_millis(2);

pub fn header_items(message_id: u64) -> Vec<RenderedAccessory> {
   CACHE.read().ok().as_deref().and_then(|map| map.get(message_id)).map_or_default(|entry| {
      entry.shown().iter().filter(|item| item.header).cloned().collect()
   })
}

pub fn cached_tint(message_id: u64) -> Option<u32> {
   CACHE.read().ok()?.get(message_id)?.shown().iter().rev().find_map(|item| item.tint)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BodyColor {
   Tint(u32),
   Mix(u32),
}

impl BodyColor {
   fn over(self, own: u32) -> u32 {
      match self {
         Self::Tint(argb) => argb_to_rgba(argb),
         Self::Mix(argb) => {
            let [r, g, b, share] = argb_to_rgba(argb).to_be_bytes();
            let own = Color::from_rgba_u32(own);
            own.mix(Color::rgba(r, g, b, own.a), f32::from(share) / 255.0)
               .to_rgba_u32()
         },
      }
   }
}

fn cached_body_color(message_id: u64) -> Option<BodyColor> {
   let cache = CACHE.read().ok()?;
   let items = cache.get(message_id)?.shown();
   let last = |color: fn(&RenderedAccessory) -> Option<u32>| items.iter().rev().find_map(color);
   let color = last(|item| item.tint)
      .map(BodyColor::Tint)
      .or_else(|| last(|item| item.text_color).map(BodyColor::Mix));
   drop(cache);
   color
}

pub const fn argb_to_rgba(argb: u32) -> u32 {
   let raw_a = (argb >> 24) & 0xFF;
   let a = if raw_a == 0 && argb != 0 { 0xFF } else { raw_a };
   ((argb & 0x00FF_FFFF) << 8) | a
}

pub fn invalidate_discord_windows() {
   const GAP: Duration = Duration::from_millis(100);
   static PENDING: AtomicBool = AtomicBool::new(false);
   static WORKER: OnceLock<mpsc::Sender<()>> = OnceLock::new();
   if PENDING.swap(true, Ordering::AcqRel) {
      return;
   }
   let worker = WORKER.get_or_init(|| {
      let (tx, rx) = mpsc::channel::<()>();
      let _ = std::thread::Builder::new()
         .name("velacord-redraw".to_owned())
         .spawn(move || {
            while rx.recv().is_ok() {
               PENDING.store(false, Ordering::Release);
               crate::modal::force_redraw();
               std::thread::sleep(GAP);
            }
         });
      tx
   });
   if worker.send(()).is_err() {
      PENDING.store(false, Ordering::Release);
      crate::modal::force_redraw();
   }
}

pub fn redraw() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::invalidate_or_fallback(&[crate::redraw::Target::Messages]);
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   invalidate_discord_windows();
}

#[derive(Clone, Copy)]
struct RenderContext {
   window: *mut c_void,
   app:    *mut c_void,
}

impl RenderContext {
   unsafe fn capture(args: Option<phoenix_sigs::locate::gpui::RenderArgs>, slots: &[usize]) -> Self {
      let pointer = |slot| ptr::with_exposed_provenance_mut(slots.get(slot).copied().unwrap_or(0));
      let render = Self {
         window: args.map_or(ptr::null_mut(), |args| pointer(args.window)),
         app:    args.and_then(|args| args.app).map_or(ptr::null_mut(), pointer),
      };
      #[cfg(any(x86_desktop, target_os = "macos"))]
      unsafe {
         crate::redraw::observe_app(render.app);
         crate::redraw::capture(crate::redraw::Target::Messages, render.window);
      }
      render
   }

   fn redraw_tint(self) {
      if !unsafe { crate::modal::request_animation_frame(self.window, self.app) } {
         redraw();
      }
   }
}

std::thread_local! {
   static RENDERING: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub fn current_rendering_message_id() -> u64 {
   RENDERING.with(std::cell::Cell::get)
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   if !gpui::supports_accessories() {
      log::warn!("desktop accessories: GPUI text/push primitives unavailable, skipping");
      return;
   }

   let row = match crate::located::MESSAGE_ROW.get(ix) {
      Ok(row) => row,
      Err(err) => {
         log::warn!("desktop accessories: {err}, skipping");
         return;
      },
   };
   WRAPS_ROWS.store(wraps_rows(&row), Ordering::Release);
   if !crate::X86_CODE {
      #[cfg(arm64_desktop)]
      if arm64::install(image, row) {
         install_body_tint(image, ix, row.func);
      }
      return;
   }

   let render_row = row.func;
   MSG_ID_OFFSET.store(row.id, Ordering::Release);
   ROW_RC.store(row.rc, Ordering::Release);
   ROW_VALUE.store(row.value, Ordering::Release);
   if let Some(args) = row.redraw {
      let _ = RENDER_ARGS.set(args);
   }

   let Some(orig) = (unsafe {
      crate::hook::<RenderRowFn>(
         image,
         render_row,
         render_row_detour as *const () as usize,
         "desktop accessories: MessageRow hook failed",
      )
   }) else {
      return;
   };
   let _ = ORIG_RENDER_ROW.set(orig);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::watch(crate::redraw::Target::Messages);
   log::info!(
      "desktop accessories: hooked MessageRow render @ {render_row:#x} (msg_id +{:#x})",
      row.id
   );

   install_body_tint(image, ix, render_row);
}

fn install_body_tint(
   image: &Image<'static>,
   ix: &crate::located::LazyIndex<'_>,
   render_row: usize,
) {
   let body = match crate::located::get("message::message_body", || {
      message::message_body(ix, render_row)
   }) {
      Ok(body) => body,
      Err(err) => {
         log::warn!("desktop accessories: {err}, skipping body tint");
         return;
      },
   };
   let (body_fn, msg_id_off, colors_off) = (body.func, body.message_id, body.row_colors);
   BODY_MSG_ID_OFFSET.store(msg_id_off, Ordering::Release);
   ROW_COLORS_OFFSET.store(colors_off, Ordering::Release);
   if !crate::X86_CODE {
      #[cfg(arm64_desktop)]
      arm64::install_body_tint(image, body_fn);
      return;
   }

   let Some(orig) = (unsafe {
      crate::hook::<BuildMessageBodyFn>(
         image,
         body_fn,
         build_body_detour as *const () as usize,
         "desktop accessories: message body tint hook failed",
      )
   }) else {
      return;
   };
   let _ = ORIG_BUILD_BODY.set(orig);
   log::info!(
      "desktop accessories: hooked message body tint @ {body_fn:#x} (msg_id +{msg_id_off:#x}, \
       row_colors +{colors_off:#x})"
   );
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn build_body_detour(
   msg: *const c_void,
   config: *mut c_void,
   a2: u64,
   a3: u64,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut c_void {
   let Some(orig) = ORIG_BUILD_BODY.get().copied() else {
      return ptr::null_mut();
   };
   let built = unsafe { tinting_body(msg, config, || orig(msg, config, a2, a3, s0, s1, s2, s3)) };
   #[cfg(x86_desktop)]
   let built = unsafe { with_lines_above(msg, built) };
   built
}

#[cfg(x86_desktop)]
unsafe fn with_lines_above(msg: *const c_void, body: *mut c_void) -> *mut c_void {
   if !active() || msg.is_null() || body.is_null() || !crate::above::ready() {
      return body;
   }
   let msg_off = BODY_MSG_ID_OFFSET.load(Ordering::Relaxed);
   let message_id = unsafe { ptr::read_unaligned(msg.cast::<u8>().add(msg_off).cast::<u64>()) };
   let wanted = CACHE.read().is_ok_and(|map| {
      map.get(message_id).is_some_and(|entry| entry.shown().iter().any(RenderedAccessory::is_above))
   });
   if message_id == 0 || !wanted {
      return body;
   }
   unsafe { crate::above::put(body, message_id) }
}

#[cfg(x86_desktop)]
pub fn lines_above(message_id: u64) -> Vec<gpui::Line> {
   CACHE.read().ok().as_deref().and_then(|map| map.get(message_id)).map_or_default(|entry| {
      entry
         .shown()
         .iter()
         .filter(|item| item.is_above())
         .cloned()
         .map(RenderedAccessory::line)
         .collect()
   })
}

#[cfg(x86_desktop)]
fn drawn_above(message_id: u64) -> bool {
   crate::above::placed(message_id)
}

#[cfg(not(x86_desktop))]
const fn drawn_above(_: u64) -> bool {
   false
}

unsafe fn tinting_body<R>(msg: *const c_void, config: *mut c_void, build: impl FnOnce() -> R) -> R {
   if !active() || msg.is_null() || config.is_null() {
      return build();
   }

   let msg_off = BODY_MSG_ID_OFFSET.load(Ordering::Relaxed);
   let message_id = unsafe { ptr::read_unaligned(msg.cast::<u8>().add(msg_off).cast::<u64>()) };
   let Some(color) = (message_id != 0)
      .then(|| cached_body_color(message_id))
      .flatten()
   else {
      return build();
   };

   let base_off = ROW_COLORS_OFFSET.load(Ordering::Relaxed);
   unsafe {
      let default_ptr = config.cast::<u8>().add(base_off);
      let saved_default = default_ptr.cast::<u32>().read_unaligned();
      default_ptr
         .cast::<u32>()
         .write_unaligned(color.over(saved_default));
      let out = build();
      default_ptr.cast::<u32>().write_unaligned(saved_default);
      out
   }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn render_row_detour(
   sret: *mut RawAnyElement,
   row: *const c_void,
   a2: usize,
   a3: usize,
   s0: usize,
   s1: usize,
   s2: usize,
   s3: usize,
   s4: usize,
   s5: usize,
   s6: usize,
   #[cfg(not(windows))] f0: f32,
) -> *mut RawAnyElement {
   let Some(orig) = ORIG_RENDER_ROW.get().copied() else {
      return sret;
   };
   let render = unsafe {
      RenderContext::capture(
         RENDER_ARGS.get().copied(),
         &[sret.addr(), row.addr(), a2, a3, s0, s1, s2, s3, s4, s5, s6],
      )
   };
   let message_id = if row.is_null() {
      0
   } else {
      let offset = MSG_ID_OFFSET.load(Ordering::Relaxed);
      unsafe { row.cast::<u8>().add(offset).cast::<u64>().read_unaligned() }
   };
   if !row.is_null() {
      double_click::pane::note(message_id, &[a2]);
      unsafe {
         let rc = row
            .cast::<u8>()
            .add(ROW_RC.load(Ordering::Relaxed))
            .cast::<[u8; 8]>()
            .read_unaligned();
         let rc = std::ptr::with_exposed_provenance::<u8>(usize::from_ne_bytes(rc));
         if !rc.is_null() {
            crate::rows::rendering(rc.add(ROW_VALUE.load(Ordering::Relaxed)), message_id);
         }
      }
   }
   let prev = RENDERING.with(|slot| slot.replace(message_id));
   let out = unsafe {
      orig(sret, row, a2, a3, s0, s1, s2, s3, s4, s5, s6, #[cfg(not(windows))] f0)
   };
   RENDERING.with(|slot| slot.set(prev));

   if !sret.is_null() {
      decorate(sret, message_id, render);
   }
   out
}

fn decorate(sret: *mut RawAnyElement, message_id: u64, render: RenderContext) {
   if message_id == 0 || !WRAPS_ROWS.load(Ordering::Acquire) {
      return;
   }
   double_click::wrap_row(sret, message_id);
   if blurred(message_id) {
      blur_row(sret);
   }
   if !active() {
      return;
   }

   let Some(items) = lookup_cached(message_id, render) else {
      return;
   };

   let tint = items.iter().rev().find_map(|item| item.tint);
   let in_text = drawn_above(message_id);
   let (header, rest): (Vec<_>, Vec<_>) = items.into_iter().partition(|item| item.header);
   let header = header.iter().map(RenderedAccessory::piece).collect::<Vec<_>>();
   let lines = rest
      .into_iter()
      .filter(|item| !item.text.is_empty() || !item.pieces.is_empty())
      .filter(|item| !(item.above && in_text))
      .map(RenderedAccessory::line)
      .collect::<Vec<_>>();
   if lines.is_empty() && header.is_empty() && tint.is_none() {
      return;
   }

   let _ = std::panic::catch_unwind(|| {
      gpui::with_app(render.app, || {
         gpui::wrap_with_accessories(sret, &header, message_id, &lines, tint);
      });
   });
}

pub fn install_optimistic_delete(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let Some(del_fn) = phoenix_runtime::gateway::original_handler("MESSAGE_DELETE") else {
      log::warn!(
         "desktop accessories: MESSAGE_DELETE handler not found, skipping optimistic delete hook"
      );
      return;
   };
   let found = crate::located::get("settings::optimistic_delete", || {
      ix.func(del_fn)
         .and_then(|handler| settings::optimistic_delete(ix, handler))
   })
   .map(|found| found.hooked(crate::X86_CODE));
   let (funcs, ids) = match found {
      Ok(Some(hooked)) => hooked,
      Ok(None) => {
         log::info!(
            "desktop accessories: no same-client optimistic delete outside ephemeral dismissals"
         );
         return;
      },
      Err(err) => {
         log::warn!("desktop accessories: {err}, skipping optimistic delete hook");
         return;
      },
   };
   if let settings::DeleteIds::Args {
      channel, message, ..
   } = ids
      && usize::from(channel.max(message)) >= DELETE_ARGS
   {
      log::warn!(
         "desktop accessories: delete ids past argument {DELETE_ARGS}, skipping optimistic delete"
      );
      return;
   }
   for (index, &func) in funcs.iter().take(MAX_DELETES).enumerate() {
      let Some(orig) = (unsafe { hook_delete(image, func, DETOURS[index], ids) }) else {
         continue;
      };
      let _ = ORIG_OPT_DELETE[index].set((orig, ids));
      log::info!("desktop accessories: hooked same-client optimistic delete @ {func:#x}");
   }
}

unsafe fn hook_delete(
   image: &Image<'static>,
   func: usize,
   detour: OptimisticDeleteFn,
   ids: settings::DeleteIds,
) -> Option<OptimisticDeleteFn> {
   const WHAT: &str = "desktop accessories: optimistic delete hook failed";
   let detour = detour as *const () as usize;
   #[cfg(arm64_desktop)]
   if matches!(ids, settings::DeleteIds::Args { sret: true, .. }) {
      return unsafe { crate::typed(image.hook_sret_entry_full(func, detour), WHAT) };
   }
   #[cfg(not(arm64_desktop))]
   let _ = ids;
   unsafe { crate::hook::<OptimisticDeleteFn>(image, func, detour, WHAT) }
}

const MAX_DELETES: usize = 2;
const DETOURS: [OptimisticDeleteFn; MAX_DELETES] = [
   optimistic_delete_detour::<0>,
   optimistic_delete_detour::<1>,
];

const DELETE_ARGS: usize = 9;

static NO_MESSAGE: u64 = u64::MAX;

unsafe extern "C" fn optimistic_delete_detour<const N: usize>(
   a0: u64,
   a1: u64,
   a2: u64,
   a3: u64,
   a4: u64,
   a5: u64,
   a6: u64,
   a7: u64,
   a8: u64,
) -> u64 {
   let Some(&(orig, ids)) = ORIG_OPT_DELETE[N].get() else {
      return 0;
   };
   let mut args = [a0, a1, a2, a3, a4, a5, a6, a7, a8];
   let (ch_ptr, msg_ptr) = match ids {
      settings::DeleteIds::Array => {
         let ids = a1 as *const *const u64;
         if ids.is_null() {
            (ptr::null(), ptr::null())
         } else {
            unsafe { (ptr::read(ids), ptr::read(ids.add(1))) }
         }
      },
      settings::DeleteIds::Args {
         channel, message, ..
      } => {
         (
            args[usize::from(channel)] as *const u64,
            args[usize::from(message)] as *const u64,
         )
      },
      settings::DeleteIds::NoMessage => (ptr::null(), ptr::null()),
   };
   if !ch_ptr.is_null() && !msg_ptr.is_null() {
      let (channel_id, message_id) = unsafe { (ptr::read(ch_ptr), ptr::read(msg_ptr)) };
      if channel_id != 0
         && message_id != 0
         && std::panic::catch_unwind(|| {
            phoenix_runtime::gateway::check_optimistic_delete(channel_id, message_id)
         })
         .unwrap_or(false)
      {
         let settings::DeleteIds::Args {
            message,
            sret: true,
            ..
         } = ids
         else {
            return 0;
         };
         args[usize::from(message)] = ptr::from_ref(&NO_MESSAGE) as u64;
      }
   }
   let [a0, a1, a2, a3, a4, a5, a6, a7, a8] = args;
   unsafe { orig(a0, a1, a2, a3, a4, a5, a6, a7, a8) }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn argb_to_rgba_preserves_channels_and_alpha() {
      assert_eq!(argb_to_rgba(0xFFF2_3F43), 0xF23F_43FF);
      assert_eq!(argb_to_rgba(0x8058_65F2), 0x5865_F280);
      assert_eq!(argb_to_rgba(0x00F2_3F43), 0xF23F_43FF);
      assert_eq!(argb_to_rgba(0), 0);
   }

   #[test]
   fn text_color_mixes_into_the_theme_text_by_its_alpha() {
      let theme = 0xDBDE_E1FF;
      assert_eq!(BodyColor::Mix(0x4DFF_0000).over(theme), 0xE69B_9DFF);
      assert_eq!(BodyColor::Mix(0xFFFF_0000).over(theme), 0xFF00_00FF);
      assert_eq!(BodyColor::Mix(0x00FF_0000).over(theme), 0xFF00_00FF);
      assert_eq!(BodyColor::Mix(0xFF00_FF00).over(0x1020_3080), 0x00FF_0080);
      assert_eq!(BodyColor::Tint(0xFF00_FF00).over(theme), 0x00FF_00FF);
   }
}

#[cfg(arm64_desktop)]
mod arm64 {
   use std::{
      ffi::c_void,
      sync::OnceLock,
   };

   use phoenix_hook::image::Image;
   use phoenix_sigs::locate::message::MessageRow;

   use super::{
      RENDERING,
      RawAnyElement,
      RenderContext,
      decorate,
   };

   type RenderFn = unsafe extern "C" fn(
      row: *const u8,
      a1: usize,
      a2: usize,
      a3: usize,
      a4: usize,
      a5: usize,
      a6: usize,
      a7: usize,
      f0: f64,
      f1: f64,
      f2: f64,
      f3: f64,
      s0: usize,
      s1: usize,
      s2: usize,
      s3: usize,
   ) -> RawAnyElement;

   static ORIG: OnceLock<RenderFn> = OnceLock::new();
   static ROW: OnceLock<MessageRow> = OnceLock::new();

   pub fn install(image: &Image<'static>, row: MessageRow) -> bool {
      let Some(orig) = (unsafe {
         crate::hook::<RenderFn>(
            image,
            row.func,
            detour as *const () as usize,
            "desktop accessories: MessageRow hook failed",
         )
      }) else {
         return false;
      };
      let _ = ORIG.set(orig);
      let _ = ROW.set(row);
      log::info!("desktop accessories: hooked MessageRow render {row:x?}");
      true
   }

   type BodyFn = unsafe extern "C" fn(
      *const c_void,
      *mut c_void,
      usize,
      usize,
      usize,
      usize,
      usize,
      usize,
   ) -> Returned;

   #[repr(C)]
   struct Returned(usize, usize);

   static BODY: OnceLock<BodyFn> = OnceLock::new();

   pub fn install_body_tint(image: &Image<'static>, func: usize) {
      let Some(orig) = (unsafe {
         crate::hook::<BodyFn>(
            image,
            func,
            body_detour as *const () as usize,
            "desktop accessories: message body tint hook failed",
         )
      }) else {
         return;
      };
      let _ = BODY.set(orig);
      log::info!("desktop accessories: hooked message body tint @ {func:#x}");
   }

   unsafe extern "C" fn body_detour(
      view: *const c_void,
      config: *mut c_void,
      a2: usize,
      a3: usize,
      a4: usize,
      a5: usize,
      a6: usize,
      a7: usize,
   ) -> Returned {
      let orig = *BODY.get().expect("the detour only runs once BODY is set");
      unsafe { super::tinting_body(view, config, || orig(view, config, a2, a3, a4, a5, a6, a7)) }
   }

   unsafe fn row_message(row: *const u8) -> Option<(*const u8, u64)> {
      let at = ROW.get()?;
      unsafe {
         let rc = row.add(at.rc).cast::<*const u8>().read_unaligned();
         if rc.is_null() {
            return None;
         }
         let message = rc.add(at.value);
         Some((message, message.add(at.message_id).cast::<u64>().read_unaligned()))
      }
   }

   unsafe extern "C" fn detour(
      row: *const u8,
      a1: usize,
      a2: usize,
      a3: usize,
      a4: usize,
      a5: usize,
      a6: usize,
      a7: usize,
      f0: f64,
      f1: f64,
      f2: f64,
      f3: f64,
      s0: usize,
      s1: usize,
      s2: usize,
      s3: usize,
   ) -> RawAnyElement {
      let orig = *ORIG.get().expect("the detour only runs once ORIG is set");
      let render = unsafe {
         RenderContext::capture(
            ROW.get().and_then(|row| row.redraw),
            &[row.addr(), a1, a2, a3, a4, a5, a6, a7, s0, s1, s2, s3],
         )
      };
      let (message, id) = if row.is_null() {
         (std::ptr::null(), 0)
      } else {
         unsafe { row_message(row) }.unwrap_or((std::ptr::null(), 0))
      };
      let valid = (1 << 32..1 << 63).contains(&id);
      if valid {
         unsafe { crate::rows::rendering(message, id) };
         crate::double_click::pane::note(id, &[a1, a2, a3]);
      }
      let prev = RENDERING.with(|slot| slot.replace(if valid { id } else { 0 }));
      crate::headers::arm64::clear_last_name_node();
      let mut out = unsafe {
         orig(
            row, a1, a2, a3, a4, a5, a6, a7, f0, f1, f2, f3, s0, s1, s2, s3,
         )
      };
      crate::headers::arm64::clear_last_name_node();
      RENDERING.with(|slot| slot.set(prev));
      if valid {
         decorate(&raw mut out, id, render);
      }
      out
   }
}
