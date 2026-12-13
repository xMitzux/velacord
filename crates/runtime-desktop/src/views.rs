use std::{
   panic::{
      self,
      AssertUnwindSafe,
   },
   ptr,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicU64,
         AtomicUsize,
         Ordering,
      },
   },
};

use phoenix_sigs::locate::views::ViewEntry;

use crate::gpui::{
   self,
   Piece,
   RawAnyElement,
};

type RenderFn = unsafe extern "C" fn(*mut RawAnyElement, usize, usize, usize) -> *mut RawAnyElement;

const DISPLAY_NONE: u8 = 3;
const POSITION_ABSOLUTE: u8 = 1;
const COVER_RADIUS_PX: f32 = 9999.0;
const COVER_ARGB: u32 = 0xFF4E_5058;
const AVATAR: &str = "mana_gpui::components::avatar::Avatar";
const AVATAR_OWNER: &str = "velacord.avatars";

struct Patch {
   id:      u64,
   plugin:  String,
   entries: Vec<usize>,
   before:  Vec<Piece>,
   after:   Vec<Piece>,
   hidden:  bool,
   covered: bool,
}

pub struct Spec {
   pub before: Vec<Piece>,
   pub after:  Vec<Piece>,
   pub hidden: bool,
}

static FOUND: OnceLock<Vec<ViewEntry>> = OnceLock::new();
static PATCHES: Mutex<Vec<Patch>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);
static AVATAR_COVER: Mutex<Option<u64>> = Mutex::new(None);

pub fn install(ix: &crate::located::LazyIndex<'_>) {
   match crate::located::VIEWS.get(ix) {
      Ok(found) => {
         log::info!("views: {} named render entries", found.entries.len());
         let _ = FOUND.set(found.entries);
      },
      Err(err) => log::warn!("views: {err}, phoenix.ui.patchView stays off"),
   }
}

fn entries(name: &str) -> Result<Vec<usize>, String> {
   let found = FOUND.get().ok_or("views were not located on this build")?;
   let exact = found
      .iter()
      .filter(|entry| entry.name == name)
      .collect::<Vec<_>>();
   let matched = if exact.is_empty() {
      let suffix = format!("::{name}");
      found
         .iter()
         .filter(|entry| entry.name.ends_with(&suffix))
         .collect::<Vec<_>>()
   } else {
      exact
   };
   let mut types = matched
      .iter()
      .map(|entry| entry.name.as_str())
      .collect::<Vec<_>>();
   types.sort_unstable();
   types.dedup();
   match types.as_slice() {
      [] => Err(format!("no view named {name}")),
      [_] => Ok(matched.iter().map(|entry| entry.render).collect()),
      several => {
         Err(format!(
            "{name} names {} views: {}",
            several.len(),
            several.join(", ")
         ))
      },
   }
}

pub fn add(plugin: &str, name: &str, spec: Spec) -> Result<u64, String> {
   patch(plugin, name, spec, false)
}

fn patch(plugin: &str, name: &str, spec: Spec, covered: bool) -> Result<u64, String> {
   let entries = entries(name)?;
   for &entry in &entries {
      hook(entry)?;
   }
   let id = NEXT.fetch_add(1, Ordering::Relaxed);
   let affected = entries.clone();
   PATCHES
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .push(Patch {
         id,
         plugin: plugin.to_owned(),
         entries,
         before: spec.before,
         after: spec.after,
         hidden: spec.hidden,
         covered,
      });
   invalidate(&affected);
   Ok(id)
}

pub fn update(id: u64, spec: Spec) {
   let mut patches = PATCHES.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(patch) = patches.iter_mut().find(|patch| patch.id == id) {
      patch.before = spec.before;
      patch.after = spec.after;
      patch.hidden = spec.hidden;
      let affected = patch.entries.clone();
      drop(patches);
      invalidate(&affected);
   }
}

pub fn remove(id: Option<u64>, plugin: &str) {
   let mut patches = PATCHES.lock().unwrap_or_else(PoisonError::into_inner);
   let mut affected = Vec::new();
   patches.retain(|patch| {
      let remove = id.map_or_else(|| patch.plugin == plugin, |id| patch.id == id);
      if remove {
         affected.extend_from_slice(&patch.entries);
      }
      !remove
   });
   drop(patches);
   if !affected.is_empty() {
      affected.sort_unstable();
      affected.dedup();
      invalidate(&affected);
   }
}

pub fn can_cover_avatars() -> bool {
   entries(AVATAR).is_ok()
}

pub fn cover_avatars(on: bool) {
   let mut held = AVATAR_COVER.lock().unwrap_or_else(PoisonError::into_inner);
   match (on, *held) {
      (true, None) => {
         let bare = Spec {
            before: Vec::new(),
            after:  Vec::new(),
            hidden: false,
         };
         match patch(AVATAR_OWNER, AVATAR, bare, true) {
            Ok(id) => *held = Some(id),
            Err(err) => log::warn!("views: avatars stay uncovered: {err}"),
         }
      },
      (false, Some(id)) => {
         *held = None;
         drop(held);
         remove(Some(id), AVATAR_OWNER);
      },
      _ => {},
   }
}

fn invalidate(entries: &[usize]) {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   for &entry in entries {
      crate::redraw::invalidate_or_fallback(&[crate::redraw::Target::View(entry)]);
   }
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   {
      let _ = entries;
      crate::modal::force_redraw();
   }
}

static SLOTS: [(AtomicUsize, AtomicUsize); DETOURS.len()] =
   [const { (AtomicUsize::new(0), AtomicUsize::new(0)) }; DETOURS.len()];
static HOOKING: Mutex<()> = Mutex::new(());

macro_rules! detours {
   ($($slot:literal)*) => {
      const DETOURS: [RenderFn; [$($slot),*].len()] = [$(detour::<$slot>),*];
   };
}
detours!(0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31);

fn hook(entry: usize) -> Result<(), String> {
   let _held = HOOKING.lock().unwrap_or_else(PoisonError::into_inner);
   if SLOTS
      .iter()
      .any(|(hooked, _)| hooked.load(Ordering::Acquire) == entry)
   {
      return Ok(());
   }
   let slot = SLOTS
      .iter()
      .position(|(hooked, _)| hooked.load(Ordering::Acquire) == 0)
      .ok_or("every view hook is taken")?;
   let image = &phoenix_runtime::state()
      .ok_or("Velacord has not started")?
      .image;
   let orig = unsafe { image.hook_entry(entry, DETOURS[slot] as usize) }
      .map_err(|err| format!("hooking {entry:#x}: {err}"))?;
   SLOTS[slot].1.store(orig, Ordering::Release);
   SLOTS[slot].0.store(entry, Ordering::Release);
   Ok(())
}

unsafe extern "C" fn detour<const SLOT: usize>(
   out: *mut RawAnyElement,
   closure: usize,
   window: usize,
   cx: usize,
) -> *mut RawAnyElement {
   let (entry, orig) = &SLOTS[SLOT];
   let ret = unsafe {
      std::mem::transmute::<usize, RenderFn>(orig.load(Ordering::Acquire))(out, closure, window, cx)
   };
   let entry = entry.load(Ordering::Acquire);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   if entry != 0 {
      unsafe {
         crate::redraw::capture(
            crate::redraw::Target::View(entry),
            ptr::with_exposed_provenance_mut(window),
         );
      }
   }
   let _ = panic::catch_unwind(AssertUnwindSafe(|| wrap(entry, out)));
   ret
}

fn wrap(entry: usize, out: *mut RawAnyElement) {
   let (mut before, mut after, mut hidden, mut covered, mut any) =
      (Vec::new(), Vec::new(), false, false, false);
   for patch in PATCHES
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .filter(|patch| patch.entries.contains(&entry))
   {
      before.extend(patch.before.iter().cloned());
      after.extend(patch.after.iter().cloned());
      hidden |= patch.hidden;
      covered |= patch.covered;
      any = true;
   }
   if !any {
      return;
   }
   let (Some(before), Some(mut after)) = (row(&before), row(&after)) else {
      return;
   };
   if covered {
      after.extend(cover());
   }
   if let Some(root) = unsafe { root_div(out) } {
      unsafe { fill(root, before, after, hidden) };
      return;
   }
   let Some(mut column) = gpui::v_stack(0.0) else {
      return;
   };
   for mut row in before {
      gpui::push_any(&mut column, &mut row);
   }
   let mut view = unsafe { ptr::read(out) };
   if hidden {
      view = hide(view);
   }
   if !gpui::push_any(&mut column, &mut view) {
      unsafe { ptr::write(out, view) };
      return;
   }
   for mut row in after {
      gpui::push_any(&mut column, &mut row);
   }
   gpui::write_any(column, out);
}

fn row(pieces: &[Piece]) -> Option<Vec<RawAnyElement>> {
   if pieces.is_empty() {
      return Some(Vec::new());
   }
   let mut row = gpui::h_row(4.0, false)?;
   if !gpui::append_pieces((&raw mut row).cast(), pieces, 0.0) {
      return None;
   }
   Some(vec![gpui::div_any(row)?])
}

fn cover() -> Option<RawAnyElement> {
   let mut veil = gpui::raw_div()?;
   gpui::style_div(&mut veil, |s| {
      s.set(s.at.position, POSITION_ABSOLUTE);
      s.lengths(&s.at.inset, gpui::gpui_px(0.0));
      s.lengths(&s.at.corner_radii, gpui::gpui_px(COVER_RADIUS_PX));
      s.solid_background(gpui::argb_to_hsla(COVER_ARGB));
   });
   gpui::div_any(veil)
}

fn hide(mut element: RawAnyElement) -> RawAnyElement {
   let Some(mut holder) = gpui::raw_div() else {
      return element;
   };
   gpui::style_div(&mut holder, |s| s.set(s.at.display, DISPLAY_NONE));
   if !gpui::push_any(&mut holder, &mut element) {
      return element;
   }
   gpui::div_any(holder).unwrap_or(element)
}

fn div_shape() -> Option<(usize, usize)> {
   static SHAPE: OnceLock<Option<(usize, usize)>> = OnceLock::new();
   *SHAPE.get_or_init(|| {
      let layout = gpui::layout()?;
      let mut div = gpui::raw_div()?;
      let boxed = unsafe {
         div.as_mut_ptr()
            .add(layout.div.interactivity)
            .cast::<usize>()
            .read_unaligned()
      };
      let element = gpui::div_any(div)?;
      let [_, data, vtable, _] = words(&element);
      let at = (0..layout.div.size * 4 / 8).find(|word| unsafe {
         ptr::with_exposed_provenance::<usize>(data)
            .add(*word)
            .read_unaligned()
            == boxed
      })?;
      Some((vtable, (at * 8).checked_sub(layout.div.interactivity)?))
   })
}

const fn words(element: &RawAnyElement) -> [usize; 4] {
   unsafe { ptr::from_ref(element).cast::<[usize; 4]>().read_unaligned() }
}

unsafe fn root_div(out: *const RawAnyElement) -> Option<*mut u8> {
   let (vtable, offset) = div_shape()?;
   let [_, data, held, _] = words(unsafe { &*out });
   (held == vtable && data != 0)
      .then(|| ptr::with_exposed_provenance_mut::<u8>(data).wrapping_add(offset))
}

#[expect(
   clippy::cast_ptr_alignment,
   reason = "a Div's children sit word-aligned in it"
)]
unsafe fn fill(root: *mut u8, before: Vec<RawAnyElement>, after: Vec<RawAnyElement>, hidden: bool) {
   const INLINE: usize = 2;
   let Some(layout) = gpui::layout() else {
      return;
   };
   let children = unsafe { root.add(layout.div.children) };
   let items = || unsafe {
      let capacity = children.add(8 * 8).cast::<usize>().read_unaligned();
      if capacity <= INLINE {
         std::slice::from_raw_parts_mut(children.cast::<RawAnyElement>(), capacity)
      } else {
         let [heap, len] = children.cast::<[usize; 2]>().read_unaligned();
         std::slice::from_raw_parts_mut(
            ptr::with_exposed_provenance_mut::<RawAnyElement>(heap),
            len,
         )
      }
   };
   if hidden {
      for item in items() {
         unsafe { ptr::write(item, hide(ptr::read(item))) };
      }
   }
   let (existing, lead) = (items().len(), before.len());
   for mut element in before.into_iter().chain(after) {
      if !gpui::push_child(children.cast(), &mut element) {
         return;
      }
   }
   items()[..existing + lead].rotate_right(lead);
}
