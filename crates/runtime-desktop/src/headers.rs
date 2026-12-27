use std::{
   collections::HashSet,
   ffi::c_void,
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      RwLock,
      mpsc,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::Decoration;
use phoenix_sigs::locate::{
   Frame,
   header,
};

use crate::{
   accessories::{
      self,
      RenderedAccessory,
      redraw,
   },
   cache::BoundedCache,
   members::{
      HEADERS,
      MIN_SNOWFLAKE,
   },
};

type ChildNodeFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
type SvgNewFn = unsafe extern "C" fn(*mut u8, *const u8, usize, f32) -> *mut u8;
type PushSvgFn = unsafe extern "C" fn(*mut c_void, *mut u8) -> *mut c_void;
type NodeNewFn = unsafe extern "C" fn() -> *mut c_void;
type TextColorFn = unsafe extern "C" fn(*mut c_void, u32) -> *mut c_void;
type PushTextFn = unsafe extern "C" fn(*mut c_void, *const SmolStr) -> *mut c_void;
type TypographyFn = unsafe extern "C" fn(*mut c_void, u32) -> *mut c_void;
type ScaleFn = unsafe extern "C" fn(f32) -> f32;
type LineHeightFn = unsafe extern "C" fn(*mut c_void, f32) -> *mut c_void;
type ImageNewFn = unsafe extern "C" fn(*mut u8, *const u8, usize, f32, f32) -> *mut u8;
type SetIdFn = unsafe extern "C" fn(*mut c_void, *mut RawString) -> *mut c_void;
type SetTooltipFn = unsafe extern "C" fn(*mut c_void, *mut SmolStr) -> *mut c_void;

const LEAF_WORDS: usize = 32;
const IMAGE_WORDS: usize = 40;
const TIP_MAX: usize = 300;
const ICON_SIZE: f32 = 24.0;
const IMAGE_SCALE: f32 = 0.75;
const SVG_SCALE: f32 = 0.84;

fn chat_size(size: f32, scale: f32) -> f32 {
   if size >= ICON_SIZE {
      size * scale
   } else {
      size
   }
}
const SITES: usize = header::MAX_HEADER_BUILDERS;

pub struct Symbols {
   nodes: Nodes,
   slots: Vec<usize>,
}

struct Nodes {
   child_node: ChildNodeFn,
   svg_new:    SvgNewFn,
   push_svg:   PushSvgFn,
   svg_color:  usize,
   text:       Option<TextFns>,
   image:      Option<ImageFns>,
   tips:       Option<TipFns>,
}

struct ImageFns {
   new:  ImageNewFn,
   push: PushSvgFn,
}

struct TipFns {
   id:      SetIdFn,
   tooltip: SetTooltipFn,
}

#[repr(C)]
struct RawString {
   cap: usize,
   ptr: *const u8,
   len: usize,
}

#[repr(C, align(16))]
struct ImageLeaf([u64; IMAGE_WORDS]);

struct TextFns {
   new:   NodeNewFn,
   color: TextColorFn,
   push:  PushTextFn,
   style: Option<NameStyle>,
}

struct NameStyle {
   typography:  TypographyFn,
   style:       u32,
   scale:       ScaleFn,
   line_height: LineHeightFn,
   height:      f32,
}

#[repr(C, align(8))]
struct SmolStr([u8; 24]);

impl SmolStr {
   const INLINE: usize = 23;
   const STATIC: u8 = 0x18;
   const MAX: usize = 64;
   const MAX_KEPT: usize = 2048;

   fn new(text: &str) -> Self {
      Self::capped(text, Self::MAX)
   }

   fn capped(text: &str, max: usize) -> Self {
      if text.len() <= Self::INLINE {
         return Self::inline(text);
      }
      let text = &text[..text.floor_char_boundary(max)];
      let Some(text) = keep(text, Self::MAX_KEPT) else {
         let cut = text.floor_char_boundary(Self::INLINE - '…'.len_utf8());
         return Self::inline(&format!("{}…", &text[..cut]));
      };
      let mut raw = [0; 24];
      raw[0] = Self::STATIC;
      raw[8..16].copy_from_slice(&text.as_ptr().addr().to_ne_bytes());
      raw[16..].copy_from_slice(&text.len().to_ne_bytes());
      Self(raw)
   }

   fn inline(text: &str) -> Self {
      let mut raw = [0; 24];
      raw[0] = u8::try_from(text.len()).unwrap_or(0);
      raw[1..=text.len()].copy_from_slice(text.as_bytes());
      Self(raw)
   }
}

static KEPT: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Mutex::default);

fn keep(text: &str, cap: usize) -> Option<&'static str> {
   let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(&known) = kept.get(text) {
      return Some(known);
   }
   if kept.len() >= cap {
      return None;
   }
   let leaked: &'static str = Box::leak(text.into());
   kept.insert(leaked);
   drop(kept);
   Some(leaked)
}

static SYMBOLS: OnceLock<Symbols> = OnceLock::new();

#[repr(C)]
struct NameColor {
   tag:  u32,
   hsla: [f32; 4],
}

fn name_tint() -> Option<NameColor> {
   if !accessories::active() {
      return None;
   }
   let argb = accessories::cached_tint(accessories::current_rendering_message_id())?;
   Some(NameColor {
      tag:  1,
      hsla: crate::gpui::argb_to_hsla(argb),
   })
}

type ProducerFn = unsafe extern "C" fn(
   usize,
   usize,
   usize,
   *const NameColor,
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
) -> *mut c_void;

static PRODUCERS: [OnceLock<ProducerFn>; SITES] = [const { OnceLock::new() }; SITES];

fn install_name_tint(image: &Image<'static>, producers: &[usize]) {
   let detours: [usize; SITES] = [
      producer_detour::<0> as *const () as usize,
      producer_detour::<1> as *const () as usize,
      producer_detour::<2> as *const () as usize,
   ];
   for ((&producer, detour), orig) in producers.iter().zip(detours).zip(&PRODUCERS) {
      let Some(hooked) = (unsafe {
         crate::hook::<ProducerFn>(
            image,
            producer,
            detour,
            "desktop headers: name color hook failed",
         )
      }) else {
         continue;
      };
      let _ = orig.set(hooked);
      log::info!("desktop headers: hooked the name color @ {producer:#x}");
   }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn producer_detour<const PRODUCER: usize>(
   a0: usize,
   a1: usize,
   a2: usize,
   color: *const NameColor,
   a4: usize,
   a5: usize,
   s0: usize,
   s1: usize,
   s2: usize,
   s3: usize,
   s4: usize,
   s5: usize,
   s6: usize,
   s7: usize,
) -> *mut c_void {
   let Some(orig) = PRODUCERS[PRODUCER].get() else {
      return std::ptr::null_mut();
   };
   let tint = std::panic::catch_unwind(name_tint).ok().flatten();
   let color = tint.as_ref().map_or(color, std::ptr::from_ref);
   unsafe { orig(a0, a1, a2, color, a4, a5, s0, s1, s2, s3, s4, s5, s6, s7) }
}

pub fn install(image: &Image<'static>, found: Result<Located, String>) {
   let (symbols, sites, extras, badges, frame, tinted) = match found {
      Ok(found) => found,
      Err(err) => {
         log::warn!("desktop headers: {err}, skipping");
         return;
      },
   };
   let detours: [usize; SITES] = [
      name_detour::<0> as *const () as usize,
      name_detour::<1> as *const () as usize,
      name_detour::<2> as *const () as usize,
   ];
   let child_node = symbols.nodes.child_node as usize;
   if SYMBOLS.set(symbols).is_err() {
      return;
   }
   let frame = frame.island(phoenix_hook::x86::Abi::of(image).arg(2));
   for (site, detour) in sites.into_iter().zip(detours) {
      match unsafe { image.hook_call(site, &frame, detour) } {
         Ok(target) if target == child_node => {
            log::info!("desktop headers: hooked the header name @ {site:#x}");
         },
         Ok(target) => log::warn!("desktop headers: {site:#x} called {target:#x}"),
         Err(err) => log::warn!("desktop headers: header name hook failed: {err}"),
      }
   }
   install_extras(image, &extras);
   install_badges(image, badges, extras.len());
   install_name_tint(image, &tinted);
}

type Located = (
   Symbols,
   Vec<usize>,
   Vec<Option<usize>>,
   Option<header::Badges>,
   Frame,
   Vec<usize>,
);

pub fn locate(image: &Image<'_>, ix: &crate::located::LazyIndex<'_>) -> Result<Located, String> {
   let found = crate::located::HEADER.get(ix)?;
   if found.sites.len() > SITES {
      return Err(format!("{} header name calls", found.sites.len()));
   }
   let svg = found.svg;
   if svg.size > LEAF_WORDS * 8 {
      return Err(format!("the node SVG leaf is {:#x} bytes", svg.size));
   }
   let symbols = unsafe {
      Symbols {
         nodes: Nodes {
            child_node: std::mem::transmute::<usize, ChildNodeFn>(found.child_node),
            svg_new:    std::mem::transmute::<usize, SvgNewFn>(svg.new),
            push_svg:   std::mem::transmute::<usize, PushSvgFn>(svg.push),
            svg_color:  svg.color,
            text:       text_fns(ix),
            image:      image_fns(ix),
            tips:       tip_fns(ix),
         },
         slots: found.sites.iter().map(|site| site.slot).collect(),
      }
   };
   let sites = found.sites.iter().map(|site| site.site).collect();
   let tinted = crate::located::get("header::name_color", || header::name_color(ix, &found))
      .inspect_err(|err| log::warn!("desktop headers: {err}, names keep their color"))
      .map_or_else(|_| Vec::new(), |color| color.producers);
   Ok((
      symbols,
      sites,
      found.sites.iter().map(|site| site.extras).collect(),
      found.badges,
      Frame::of(phoenix_hook::x86::Abi::of(image)),
      tinted,
   ))
}

#[cfg(x86_desktop)]
fn image_fns(ix: &crate::located::LazyIndex<'_>) -> Option<ImageFns> {
   let found = crate::located::HEADER_IMAGE
      .get(ix)
      .inspect_err(|err| log::warn!("desktop headers: {err}, badges stay single color"))
      .ok()?;
   if found.size > IMAGE_WORDS * 8 {
      log::warn!(
         "desktop headers: the node image is {:#x} bytes, badges stay single color",
         found.size
      );
      return None;
   }
   log::info!("desktop headers: node images {found:x?}");
   unsafe {
      Some(ImageFns {
         new:  std::mem::transmute::<usize, ImageNewFn>(found.new),
         push: std::mem::transmute::<usize, PushSvgFn>(found.push),
      })
   }
}

#[cfg(not(x86_desktop))]
const fn image_fns(_ix: &crate::located::LazyIndex<'_>) -> Option<ImageFns> {
   None
}

#[cfg(x86_desktop)]
fn tip_fns(ix: &crate::located::LazyIndex<'_>) -> Option<TipFns> {
   let found = crate::located::HEADER_TOOLTIP
      .get(ix)
      .inspect_err(|err| log::warn!("desktop headers: {err}, badges get no tooltip"))
      .ok()?;
   log::info!("desktop headers: node tooltips {found:x?}");
   unsafe {
      Some(TipFns {
         id:      std::mem::transmute::<usize, SetIdFn>(found.id),
         tooltip: std::mem::transmute::<usize, SetTooltipFn>(found.tooltip),
      })
   }
}

#[cfg(not(x86_desktop))]
const fn tip_fns(_ix: &crate::located::LazyIndex<'_>) -> Option<TipFns> {
   None
}

fn text_fns(ix: &crate::located::LazyIndex<'_>) -> Option<TextFns> {
   let text = crate::located::HEADER_TEXT
      .get(ix)
      .inspect_err(|err| log::warn!("desktop headers: {err}, drawing icons only"))
      .ok()?;
   #[cfg(x86_desktop)]
   let style = crate::located::NAME_STYLE
      .get(ix)
      .inspect_err(|err| log::warn!("desktop headers: {err}, text keeps the default font"))
      .ok();
   #[cfg(not(x86_desktop))]
   let style = None::<header::NameStyle>;
   unsafe {
      Some(TextFns {
         new:   std::mem::transmute::<usize, NodeNewFn>(text.new),
         color: std::mem::transmute::<usize, TextColorFn>(text.color),
         push:  std::mem::transmute::<usize, PushTextFn>(text.push),
         style: style.map(|style| {
            NameStyle {
               typography:  std::mem::transmute::<usize, TypographyFn>(style.typography),
               style:       style.style,
               scale:       std::mem::transmute::<usize, ScaleFn>(style.scale),
               line_height: std::mem::transmute::<usize, LineHeightFn>(style.line_height),
               height:      style.height,
            }
         }),
      })
   }
}

static AUTHORS: LazyLock<RwLock<BoundedCache<u64>>> =
   LazyLock::new(|| RwLock::new(BoundedCache::new(MAX_AUTHORS)));
static RESOLVER: OnceLock<mpsc::Sender<u64>> = OnceLock::new();
const MAX_AUTHORS: usize = 2048;

#[derive(serde::Deserialize)]
struct Authored {
   author: Author,
}

#[derive(serde::Deserialize)]
struct Author {
   id: String,
}

pub fn rendered(message_id: u64, json: Option<&str>) {
   if !HEADERS.active() || message_id < MIN_SNOWFLAKE {
      return;
   }
   let author = json
      .and_then(|json| serde_json::from_str::<Authored>(json).ok())
      .and_then(|authored| authored.author.id.parse::<u64>().ok());
   let Some(author) = author else {
      let _ = author_of(message_id);
      return;
   };
   if let Ok(mut map) = AUTHORS.write() {
      map.insert(message_id, author);
   }
   let _ = HEADERS.lookup(author);
}

fn author_of(message_id: u64) -> Option<u64> {
   if let Some(&author) = AUTHORS.read().ok()?.get(message_id) {
      return (author != 0).then_some(author);
   }
   let queue = AUTHORS.write().is_ok_and(|mut map| {
      if map.contains_key(message_id) {
         return false;
      }
      map.insert(message_id, 0);
      true
   });
   if queue {
      let _ = resolver().send(message_id);
   }
   None
}

fn resolver() -> &'static mpsc::Sender<u64> {
   RESOLVER.get_or_init(|| {
      let (tx, rx) = mpsc::channel::<u64>();
      let _ = std::thread::Builder::new()
         .name("velacord-authors".to_owned())
         .spawn(move || {
            while let Ok(message_id) = rx.recv() {
               let Some(revision) = AUTHORS.read().ok().and_then(|map| {
                  if map.get(message_id) == Some(&0) {
                     map.revision(message_id)
                  } else {
                     None
                  }
               }) else {
                  continue;
               };
               let Some(author) = crate::known_message::author(message_id) else {
                  continue;
               };
               let stored = AUTHORS
                  .write()
                  .is_ok_and(|mut map| map.replace_at(message_id, revision, author).is_some());
               if stored && HEADERS.lookup(author).is_some() {
                  redraw();
               }
            }
         });
      tx
   })
}

static WITH_HEADER: LazyLock<RwLock<BoundedCache<()>>> =
   LazyLock::new(|| RwLock::new(BoundedCache::new(MAX_AUTHORS)));

fn active() -> bool {
   HEADERS.active() || phoenix_runtime::wasm_decorates(Decoration::MessageHeader)
}

pub fn has_header(message_id: u64) -> bool {
   WITH_HEADER
      .read()
      .is_ok_and(|seen| seen.contains_key(message_id))
}

fn drawn_for_message(message_id: u64) -> Vec<RenderedAccessory> {
   if message_id < MIN_SNOWFLAKE {
      return Vec::new();
   }
   let mut drawn = if HEADERS.active() {
      author_of(message_id)
         .and_then(|author| HEADERS.lookup(author))
         .unwrap_or_default()
   } else {
      Vec::new()
   };
   if phoenix_runtime::wasm_decorates(Decoration::MessageHeader) {
      if !has_header(message_id)
         && let Ok(mut seen) = WITH_HEADER.write()
      {
         seen.insert(message_id, ());
      }
      drawn.extend(accessories::header_items(message_id));
   }
   drawn
}

#[cfg(arm64_desktop)]
fn icons_for_message(message_id: u64) -> Vec<crate::gpui::Icon> {
   drawn_for_message(message_id)
      .into_iter()
      .flat_map(|item| item.icons)
      .collect()
}

fn drawn(symbols: &Symbols, site: usize, frame: *const u8) -> (u64, Vec<RenderedAccessory>) {
   let Some(&slot) = symbols.slots.get(site) else {
      return (0, Vec::new());
   };
   let message_id = unsafe { frame.add(slot).cast::<u64>().read_unaligned() };
   (message_id, drawn_for_message(message_id))
}

fn push_svg(nodes: &Nodes, node: *mut c_void, size: f32, icon: &crate::gpui::Icon) -> *mut c_void {
   let path = icon.path();
   let mut leaf = [0u64; LEAF_WORDS];
   let leaf = leaf.as_mut_ptr().cast::<u8>();
   unsafe {
      (nodes.svg_new)(leaf, path.as_ptr(), path.len(), size);
      if let Some(argb) = icon.color {
         leaf.add(nodes.svg_color).cast::<u32>().write_unaligned(1);
         leaf
            .add(nodes.svg_color + 4)
            .cast::<u32>()
            .write_unaligned(accessories::argb_to_rgba(argb));
      }
      (nodes.push_svg)(node, leaf)
   }
}

fn push_image(image: &ImageFns, node: *mut c_void, size: f32, uri: &str) -> *mut c_void {
   let mut leaf = ImageLeaf([0; IMAGE_WORDS]);
   let leaf = leaf.0.as_mut_ptr().cast::<u8>();
   unsafe {
      (image.new)(leaf, uri.as_ptr(), uri.len(), size, size);
      (image.push)(node, leaf)
   }
}

fn push_leaf(nodes: &Nodes, node: *mut c_void, size: f32, icon: &crate::gpui::Icon) -> *mut c_void {
   match (&nodes.image, icon.uri.as_deref()) {
      (Some(image), Some(uri)) if !uri.is_empty() => {
         push_image(image, node, chat_size(size, IMAGE_SCALE), uri)
      },
      _ => push_svg(nodes, node, chat_size(size, SVG_SCALE), icon),
   }
}

fn tip_node(nodes: &Nodes, key: u64, index: usize, tip: &str) -> Option<*mut c_void> {
   let tips = nodes.tips.as_ref()?;
   let text = nodes.text.as_ref()?;
   let id = crate::gpui::intern_str(&format!("vcb{key:x}-{index}"));
   let mut raw = RawString {
      cap: 0,
      ptr: id.as_ptr(),
      len: id.len(),
   };
   let mut label = SmolStr::capped(tip, TIP_MAX);
   unsafe {
      let mut wrap = (text.new)();
      if wrap.is_null() {
         return None;
      }
      wrap = (tips.id)(wrap, &raw mut raw);
      if wrap.is_null() {
         return None;
      }
      wrap = (tips.tooltip)(wrap, &raw mut label);
      (!wrap.is_null()).then_some(wrap)
   }
}

fn append_icons(
   nodes: &Nodes,
   mut node: *mut c_void,
   size: f32,
   icons: &[crate::gpui::Icon],
   key: u64,
   slot: usize,
) -> *mut c_void {
   for (index, icon) in icons.iter().enumerate() {
      let index = slot + index;
      let wrap = icon
         .tip
         .as_deref()
         .filter(|_| key != 0)
         .and_then(|tip| tip_node(nodes, key, index, tip));
      node = match wrap {
         Some(wrap) => {
            let wrap = push_leaf(nodes, wrap, size, icon);
            if wrap.is_null() {
               break;
            }
            unsafe { (nodes.child_node)(node, wrap) }
         },
         None => push_leaf(nodes, node, size, icon),
      };
      if node.is_null() {
         break;
      }
   }
   node
}

fn append_text(
   node: *mut c_void,
   child_node: ChildNodeFn,
   fns: &TextFns,
   text: &str,
   color: Option<u32>,
) -> *mut c_void {
   let text = SmolStr::new(text);
   unsafe {
      let mut piece = (fns.new)();
      if !piece.is_null()
         && let Some(name) = &fns.style
      {
         piece = (name.typography)(piece, name.style);
         if !piece.is_null() {
            piece = (name.line_height)(piece, (name.scale)(name.height));
         }
      }
      if !piece.is_null()
         && let Some(argb) = color
      {
         piece = (fns.color)(piece, accessories::argb_to_rgba(argb));
      }
      if !piece.is_null() {
         piece = (fns.push)(piece, &raw const text);
      }
      if piece.is_null() {
         node
      } else {
         child_node(node, piece)
      }
   }
}

unsafe extern "C" fn name_detour<const SITE: usize>(
   node: *mut c_void,
   child: *mut c_void,
   frame: *const u8,
) -> *mut c_void {
   let Some(symbols) = SYMBOLS.get() else {
      return node;
   };
   let node = unsafe { (symbols.nodes.child_node)(node, child) };
   if !active() || node.is_null() || frame.is_null() {
      return node;
   }
   let Ok((message_id, drawn)) = std::panic::catch_unwind(|| drawn(symbols, SITE, frame)) else {
      return node;
   };
   if EXTRAS.get(SITE).is_none_or(|orig| orig.get().is_none()) {
      return append_drawn(&symbols.nodes, node, drawn, ICON_SIZE, message_id);
   }
   let (roles, drawn) = drawn
      .into_iter()
      .partition::<Vec<_>, _>(|item| item.side == accessories::Side::End);
   ROLES.set((!roles.is_empty()).then_some((message_id, roles)));
   append_drawn(&symbols.nodes, node, drawn, ICON_SIZE, message_id)
}

type ExtrasFn = unsafe extern "C" fn(*mut c_void, *mut Extras) -> *mut c_void;

static EXTRAS: [OnceLock<ExtrasFn>; SITES] = [const { OnceLock::new() }; SITES];

std::thread_local! {
   static ROLES: std::cell::Cell<Option<(u64, Vec<RenderedAccessory>)>> =
      const { std::cell::Cell::new(None) };
}

fn install_extras(image: &Image<'static>, found: &[Option<usize>]) {
   let detours: [usize; SITES] = [
      extras_detour::<0> as *const () as usize,
      extras_detour::<1> as *const () as usize,
      extras_detour::<2> as *const () as usize,
   ];
   for ((extras, detour), orig) in found.iter().zip(detours).zip(&EXTRAS) {
      let Some(site) = *extras else {
         log::warn!("desktop headers: no badge list after a header name, roles stay at the name");
         continue;
      };
      match unsafe { image.hook_call(site, &[], detour) } {
         Ok(target) => {
            let _ = orig.set(unsafe { std::mem::transmute::<usize, ExtrasFn>(target) });
            log::info!("desktop headers: hooked the header badges @ {site:#x}");
         },
         Err(err) => log::warn!("desktop headers: header badges hook failed: {err}"),
      }
   }
}

type BadgesFn = unsafe extern "C" fn(*const u8, usize) -> *mut c_void;

const BADGES_CAP: usize = 0x100;

static BADGES: OnceLock<(BadgesFn, header::Badges)> = OnceLock::new();

std::thread_local! {
   static ICON: std::cell::Cell<*mut c_void> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

fn install_badges(image: &Image<'static>, found: Option<header::Badges>, sites: usize) {
   let Some(found) = found.filter(|found| found.size <= BADGES_CAP) else {
      log::warn!("desktop headers: server tag and role icon stay together");
      return;
   };
   if EXTRAS.iter().filter(|orig| orig.get().is_some()).count() != sites {
      return;
   }
   let Some(orig) = (unsafe {
      crate::hook::<BadgesFn>(
         image,
         found.func,
         badges_detour as *const () as usize,
         "desktop headers: header badges",
      )
   }) else {
      return;
   };
   let _ = BADGES.set((orig, found));
   log::info!(
      "desktop headers: hooked the tag and role icon @ {:#x}",
      found.func
   );
}

unsafe extern "C" fn badges_detour(item: *const u8, flag: usize) -> *mut c_void {
   let Some((orig, found)) = BADGES.get() else {
      return std::ptr::null_mut();
   };
   if item.is_null() || !phoenix_runtime::wasm_decorates(Decoration::AuthorRole) {
      return unsafe { orig(item, flag) };
   }
   let read = |at: usize| unsafe { item.add(at).cast::<usize>().read_unaligned() };
   if read(found.icon) == 0 {
      ICON.set(std::ptr::null_mut());
      return unsafe { orig(item, flag) };
   }
   let without = |at: usize| {
      let mut copy = [0u64; BADGES_CAP / 8];
      let copy = copy.as_mut_ptr().cast::<u8>();
      unsafe {
         std::ptr::copy_nonoverlapping(item, copy, found.size);
         copy.add(at).cast::<usize>().write_unaligned(0);
         orig(copy, flag)
      }
   };
   ICON.set(without(found.tag));
   without(found.icon)
}

#[repr(C)]
struct Extras {
   some:   u64,
   next:   usize,
   count:  usize,
   badges: *mut c_void,
}

unsafe extern "C" fn extras_detour<const SITE: usize>(
   mut node: *mut c_void,
   list: *mut Extras,
) -> *mut c_void {
   let Some(orig) = EXTRAS[SITE].get() else {
      return node;
   };
   let icon = ICON.replace(std::ptr::null_mut());
   let roles = ROLES.take();
   if roles.is_none() && icon.is_null() {
      return unsafe { orig(node, list) };
   }
   if let Some(symbols) = SYMBOLS.get()
      && let Some(extras) = unsafe { list.as_mut() }
      && !node.is_null()
   {
      let nodes = &symbols.nodes;
      let add = |node: *mut c_void, child: *mut c_void| {
         if node.is_null() || child.is_null() {
            node
         } else {
            unsafe { (nodes.child_node)(node, child) }
         }
      };
      let tag = if extras.some == 1 && extras.next == 0 && extras.count > 0 {
         std::mem::replace(&mut extras.badges, std::ptr::null_mut())
      } else {
         std::ptr::null_mut()
      };
      if let Some((message_id, roles)) = roles {
         node = append_after(nodes, node, roles, ICON_SIZE, message_id, DOT.trim_start());
         node = add(node, icon);
         if let Some(fns) = &nodes.text
            && !tag.is_null()
            && !node.is_null()
         {
            node = append_text(node, nodes.child_node, fns, DOT, None);
         }
         node = add(node, tag);
      } else {
         node = add(node, tag);
         node = add(node, icon);
      }
   }
   unsafe { orig(node, list) }
}

#[cfg(x86_desktop)]
pub fn append_faces(mut node: *mut c_void, uris: &[&str], size: f32) -> *mut c_void {
   let Some(nodes) = SYMBOLS.get().map(|symbols| &symbols.nodes) else {
      return node;
   };
   let Some(image) = nodes.image.as_ref() else {
      return node;
   };
   if let Some(fns) = &nodes.text
      && !uris.is_empty()
   {
      node = append_text(node, nodes.child_node, fns, "\u{2009}", None);
   }
   for uri in uris {
      if node.is_null() {
         break;
      }
      let mut leaf = ImageLeaf([0; IMAGE_WORDS]);
      let leaf = leaf.0.as_mut_ptr().cast::<u8>();
      unsafe {
         (image.new)(leaf, uri.as_ptr(), uri.len(), size, size);
         node = (image.push)(node, leaf);
      }
   }
   node
}

pub fn append_to_node(
   node: *mut c_void,
   drawn: Vec<RenderedAccessory>,
   icon_size: f32,
   key: u64,
) -> *mut c_void {
   SYMBOLS.get().map_or(node, |symbols| {
      append_drawn(&symbols.nodes, node, drawn, icon_size, key)
   })
}

fn nodes() -> Option<&'static Nodes> {
   #[cfg(arm64_desktop)]
   return arm64::nodes();
   #[cfg(not(arm64_desktop))]
   SYMBOLS.get().map(|symbols| &symbols.nodes)
}

pub fn can_append() -> bool {
   nodes().is_some()
}

pub fn append_pieces(
   mut node: *mut c_void,
   pieces: &[crate::gpui::Piece],
   icon_size: f32,
   [key, part]: [u64; 2],
) -> *mut c_void {
   const PER_PART: usize = 100;
   let Some(nodes) = nodes() else {
      return node;
   };
   let mut slot = usize::try_from(part).unwrap_or(0) * PER_PART;
   for piece in pieces {
      node = append_icons(nodes, node, icon_size, &piece.icons, key, slot);
      slot += piece.icons.len();
      if let Some(fns) = &nodes.text
         && !piece.text.is_empty()
      {
         node = append_text(node, nodes.child_node, fns, &piece.text, piece.color);
      }
   }
   node
}

const DOT: &str = " \u{b7} ";

fn append_drawn(
   nodes: &Nodes,
   node: *mut c_void,
   drawn: Vec<RenderedAccessory>,
   icon_size: f32,
   key: u64,
) -> *mut c_void {
   append_after(nodes, node, drawn, icon_size, key, DOT)
}

fn append_after(
   nodes: &Nodes,
   mut node: *mut c_void,
   drawn: Vec<RenderedAccessory>,
   icon_size: f32,
   key: u64,
   lead: &str,
) -> *mut c_void {
   let mut previous: Option<bool> = None;
   let mut slot = 0;
   let drawn = drawn.into_iter().flat_map(|item| {
      if item.pieces.is_empty() {
         vec![item]
      } else {
         item
            .pieces
            .into_iter()
            .map(|piece| {
               RenderedAccessory {
                  text: piece.text,
                  color: piece.color,
                  icons: piece.icons,
                  ..RenderedAccessory::default()
               }
            })
            .collect()
      }
   });
   for item in drawn {
      let Some(fns) = &nodes.text else {
         if !item.icons.is_empty() {
            node = append_icons(nodes, node, icon_size, &item.icons, key, slot);
            slot += item.icons.len();
            if node.is_null() {
               break;
            }
         }
         continue;
      };
      let text = item.icons.is_empty();
      if text && item.text.is_empty() {
         continue;
      }
      let gap = match (previous, text) {
         (None, true) => lead,
         (Some(_), true) => DOT,
         (None, false) => "\u{2009}",
         (Some(_), false) => " ",
      };
      node = append_text(node, nodes.child_node, fns, gap, None);
      if node.is_null() {
         break;
      }
      node = if text {
         append_text(node, nodes.child_node, fns, &item.text, item.color)
      } else {
         let icons = append_icons(nodes, node, icon_size, &item.icons, key, slot);
         slot += item.icons.len();
         icons
      };
      if node.is_null() {
         break;
      }
      previous = Some(text);
   }
   if previous.is_some()
      && !node.is_null()
      && let Some(fns) = &nodes.text
   {
      node = append_text(node, nodes.child_node, fns, " ", None);
   }
   node
}

#[cfg(arm64_desktop)]
pub mod arm64 {
   use std::{
      cell::Cell,
      ffi::c_void,
      sync::OnceLock,
   };

   use phoenix_hook::image::{
      Image,
      sret_caller,
   };

   #[cfg(target_os = "macos")] use super::text_fns;
   use super::{
      ChildNodeFn,
      ICON_SIZE,
      LEAF_WORDS,
      Nodes,
      PushSvgFn,
      RenderedAccessory,
      SvgNewFn,
      accessories,
      active,
      append_drawn,
      append_icons,
      icons_for_message,
      name_tint,
   };

   type NameProducerFn = unsafe extern "C" fn(
      usize,
      usize,
      usize,
      usize,
      usize,
      usize,
      usize,
      usize,
      f64,
      f64,
      f64,
      f64,
      f64,
      f64,
      f64,
      f64,
      usize,
      usize,
      usize,
      usize,
      usize,
      usize,
      usize,
      usize,
   ) -> *mut c_void;

   struct Symbols {
      orig_name: NameProducerFn,
      nodes:     Nodes,
      tints:     bool,
   }

   static SYMBOLS: OnceLock<Symbols> = OnceLock::new();

   std::thread_local! {
      static LAST_NAME_NODE: Cell<usize> = const { Cell::new(0) };
   }

   pub fn clear_last_name_node() {
      LAST_NAME_NODE.set(0);
   }

   pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
      let header = match crate::located::HEADER.get(ix) {
         Ok(header) => header,
         Err(err) => {
            log::warn!("desktop headers: {err}, skipping");
            return;
         },
      };
      let Some(name_producer) = header.shared_producer() else {
         log::warn!("desktop headers: no header name calls, skipping");
         return;
      };
      if header.svg.size > LEAF_WORDS * 8 {
         log::warn!(
            "desktop headers: the node SVG leaf is {:#x} bytes, skipping",
            header.svg.size
         );
         return;
      }
      let tints = crate::located::get("header::name_color", || {
         phoenix_sigs::locate::header::name_color(ix, &header)
      })
      .inspect_err(|err| log::warn!("desktop headers: {err}, names keep their color"))
      .is_ok_and(|color| color.producers.contains(&name_producer));
      let Some(svg_new_thunk) = sret_caller(header.svg.new) else {
         log::warn!("desktop headers: no memory for svg_new thunk");
         return;
      };
      let Some(orig_name) = (unsafe {
         crate::hook::<NameProducerFn>(
            image,
            name_producer,
            name_producer_detour as *const () as usize,
            "desktop headers: name producer hook failed",
         )
      }) else {
         return;
      };
      let Some(orig_child) = (unsafe {
         crate::hook::<ChildNodeFn>(
            image,
            header.child_node,
            child_node_detour as *const () as usize,
            "desktop headers: child_node hook failed",
         )
      }) else {
         return;
      };
      #[cfg(target_os = "macos")]
      let text = text_fns(ix);
      #[cfg(not(target_os = "macos"))]
      let text = None;
      let symbols = unsafe {
         Symbols {
            orig_name,
            nodes: Nodes {
               child_node: orig_child,
               svg_new: std::mem::transmute::<usize, SvgNewFn>(svg_new_thunk),
               push_svg: std::mem::transmute::<usize, PushSvgFn>(header.svg.push),
               svg_color: header.svg.color,
               text,
               image: None,
               tips: None,
            },
            tints,
         }
      };
      let _ = SYMBOLS.set(symbols);
      log::info!(
         "desktop headers: hooked name @ {:#x} and child_node @ {:#x}",
         name_producer,
         header.child_node
      );
   }

   #[allow(clippy::too_many_arguments)]
   unsafe extern "C" fn name_producer_detour(
      a0: usize,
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
      f4: f64,
      f5: f64,
      f6: f64,
      f7: f64,
      s0: usize,
      s1: usize,
      s2: usize,
      s3: usize,
      s4: usize,
      s5: usize,
      s6: usize,
      s7: usize,
   ) -> *mut c_void {
      let Some(symbols) = SYMBOLS.get() else {
         return std::ptr::null_mut();
      };
      let tint = symbols
         .tints
         .then(|| std::panic::catch_unwind(name_tint).ok().flatten())
         .flatten();
      let a3 = tint
         .as_ref()
         .map_or(a3, |tint| std::ptr::from_ref(tint).addr());
      let ret = unsafe {
         (symbols.orig_name)(
            a0, a1, a2, a3, a4, a5, a6, a7, f0, f1, f2, f3, f4, f5, f6, f7, s0, s1, s2, s3, s4, s5,
            s6, s7,
         )
      };
      if active() && !ret.is_null() {
         LAST_NAME_NODE.set(ret as usize);
      }
      ret
   }

   pub fn nodes() -> Option<&'static Nodes> {
      SYMBOLS.get().map(|symbols| &symbols.nodes)
   }

   pub fn append_to_node(
      node: *mut c_void,
      drawn: Vec<RenderedAccessory>,
      icon_size: f32,
   ) -> *mut c_void {
      SYMBOLS.get().map_or(node, |symbols| {
         append_drawn(&symbols.nodes, node, drawn, icon_size, 0)
      })
   }

   unsafe extern "C" fn child_node_detour(node: *mut c_void, child: *mut c_void) -> *mut c_void {
      let Some(symbols) = SYMBOLS.get() else {
         return node;
      };
      let node = unsafe { (symbols.nodes.child_node)(node, child) };
      let last = LAST_NAME_NODE.get();
      if last == 0 || child as usize != last {
         return node;
      }
      LAST_NAME_NODE.set(0);
      if !active() || node.is_null() {
         return node;
      }
      let message_id = accessories::current_rendering_message_id();
      let Ok(icons) = std::panic::catch_unwind(|| icons_for_message(message_id)) else {
         return node;
      };
      append_icons(&symbols.nodes, node, ICON_SIZE, &icons, 0, 0)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn smol_str_inlines_short_text_and_borrows_long_text() {
      let short = SmolStr::new("wumpus");
      assert_eq!(short.0[0], 6);
      assert_eq!(&short.0[1..7], b"wumpus");
      assert!(short.0[7..].iter().all(|&byte| byte == 0));

      let text = "a".repeat(SmolStr::INLINE + 1);
      let long = SmolStr::new(&text);
      assert_eq!(long.0[0], SmolStr::STATIC);
      let len = usize::from_ne_bytes(long.0[16..].try_into().unwrap());
      let ptr = usize::from_ne_bytes(long.0[8..16].try_into().unwrap()) as *const u8;
      assert_eq!(
         unsafe { std::slice::from_raw_parts(ptr, len) },
         text.as_bytes()
      );

      let cut = SmolStr::new(&"é".repeat(SmolStr::MAX));
      let len = usize::from_ne_bytes(cut.0[16..].try_into().unwrap());
      assert_eq!(len, SmolStr::MAX);
   }
}
