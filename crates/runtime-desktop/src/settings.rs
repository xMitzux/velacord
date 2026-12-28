use std::{
   cell::Cell,
   ffi::c_void,
   ptr,
   sync::{
      OnceLock,
      atomic::{
         AtomicU8,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   index::Isa,
   locate::settings::{
      self as locate,
      PageArg,
      Push,
      SectionArgs,
      SettingsTitle,
      SidebarRows,
   },
};

use crate::{
   detour::{
      Original,
      function_at,
      guarded,
   },
   gpui::{
      self,
      RawAnyElement,
      RcFnVtbl,
      Scratch,
      SharedString,
      Tab,
   },
   host::{
      Parts,
      word_at,
   },
   located::{
      LazyIndex,
      get,
   },
   sret_wrap,
   switches::Flag,
};

const LARGEST_ENTRY: usize = 0x200;
const LARGEST_CLICK: usize = 0x40;
const MOST_ROWS: usize = 0x400;
const PAGES: usize = Tab::ALL.len();

type Any = *mut c_void;
type SectionFn = unsafe extern "C" fn(
   out: *mut RawAnyElement,
   state: Any,
   data: Any,
   table: *const c_void,
   window: Any,
   cx: Any,
) -> *mut RawAnyElement;
type BoxedSectionFn =
   unsafe extern "C" fn(*mut RawAnyElement, u32, *const Section) -> *mut RawAnyElement;
type SidebarFn = unsafe extern "C" fn(
   out: *mut RawAnyElement,
   state: Any,
   data: Any,
   window: Any,
   cx: Any,
) -> *mut RawAnyElement;
type PageChangedFn = unsafe extern "C" fn(Any, Any) -> usize;
type SetPageFn = unsafe extern "C" fn(state: Any, page: u8, cx: Any);
type ClickRowFn = unsafe extern "C" fn(state: Any, page: usize, cx: Any, spare: usize) -> usize;
type SelectedFn = unsafe extern "C" fn(u8) -> u8;
type PushFn = unsafe extern "C" fn(list: *mut u8, entry: *mut u8);
type GrowFn = unsafe extern "C" fn(list: *mut u8);
type HeadingFn = unsafe extern "C" fn(*mut u8, *const Heading) -> *mut u8;
type RowFn = unsafe extern "C" fn(
   out: *mut u8,
   id: *const u8,
   id_len: usize,
   label: *const SharedString,
   icon: u16,
   selected: bool,
   danger: bool,
   click: *const u8,
) -> *mut u8;
type NameFn = unsafe extern "C" fn(out: Any, page: u8) -> Any;
type HeaderFn = unsafe extern "C" fn(Any, usize, usize, usize, usize) -> Any;
type TranslateFn = unsafe extern "C" fn(
   out: Any,
   key: *const u8,
   key_len: usize,
   hash: u64,
   otherwise: *const Untranslated,
) -> Any;

#[repr(C)]
struct Section {
   state:  Any,
   data:   Any,
   table:  *const c_void,
   window: Any,
   cx:     Any,
}

#[repr(C)]
struct Untranslated {
   text: *const u8,
   len:  usize,
   one:  usize,
   zero: usize,
}

#[repr(C)]
struct Heading {
   kind:     usize,
   key:      *const u8,
   key_len:  usize,
   text:     *const u8,
   text_len: usize,
   hash:     u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
   OwnRows,
   PhoenixPage,
}

struct Growing {
   grow:  GrowFn,
   bytes: usize,
}

struct Category {
   after:     usize,
   kind:      usize,
   separator: u32,
   icons:     [u16; PAGES],
   clicks:    [RcFnVtbl; PAGES],
   list_at:   Option<isize>,
}

struct Rows {
   row:          RowFn,
   set_page:     SetPageFn,
   icon:         u16,
   click:        RcFnVtbl,
   click_offset: usize,
   log_out:      usize,
   growing:      Option<Growing>,
   category:     Option<Category>,
}

struct SelectedCall {
   at:       usize,
   call:     u32,
   replaced: Flag,
}

static SECTION: Original<SectionFn> = Original::new();
static BOXED_SECTION: Original<BoxedSectionFn> = Original::new();
static SIDEBAR: Original<SidebarFn> = Original::new();
static PAGE_CHANGED: Original<PageChangedFn> = Original::new();
static CLICK_ROW: Original<ClickRowFn> = Original::new();
static PUSH: Original<PushFn> = Original::new();
static HEADING: Original<HeadingFn> = Original::new();
static NAME: Original<NameFn> = Original::new();
static HEADER: Original<HeaderFn> = Original::new();
static SELECTED: Original<SelectedFn> = Original::new();

static PLACE: OnceLock<Place> = OnceLock::new();
static PAGE_AT: OnceLock<usize> = OnceLock::new();
static ROWS: OnceLock<Rows> = OnceLock::new();
static TRANSLATE: OnceLock<TranslateFn> = OnceLock::new();
static HEADER_PAGE: OnceLock<PageArg> = OnceLock::new();
static SELECTED_CALL: OnceLock<SelectedCall> = OnceLock::new();
static PHOENIX: AtomicU8 = AtomicU8::new(0);
static OPEN: Flag = Flag::off();
static MOVE_TO_PHOENIX: Flag = Flag::off();

thread_local! {
   static PAST_CATEGORY: Cell<bool> = const { Cell::new(false) };
   static NEXT_HEADING: Cell<*mut u8> = const { Cell::new(ptr::null_mut()) };
   static MOVING: Cell<bool> = const { Cell::new(false) };
   static NOTHING_SELECTED: Cell<bool> = const { Cell::new(false) };
   static TITLED: Cell<Option<u8>> = const { Cell::new(None) };
}

pub fn hooked() -> bool {
   SECTION.is_hooked() || BOXED_SECTION.is_hooked()
}

pub fn has_sidebar_pages() -> bool {
   PLACE.get() == Some(&Place::OwnRows) && ROWS.get().is_some_and(|rows| rows.category.is_some())
}

pub fn refresh() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::invalidate_or_fallback(&[crate::redraw::Target::Settings]);
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   crate::modal::force_redraw();
}

type Done<T = ()> = Result<T, String>;

fn sure(hooked: bool, otherwise: &str) -> Done {
   hooked.then_some(()).ok_or_else(|| otherwise.to_owned())
}

fn phoenix() -> u8 {
   PHOENIX.load(Ordering::Acquire)
}

unsafe fn page_of(state: *const c_void) -> Option<u8> {
   let at = *PAGE_AT.get()?;
   (!state.is_null()).then(|| unsafe { state.cast::<u8>().add(at).read() })
}

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   if let Err(err) = take_place(image, ix) {
      log::warn!("desktop settings: {err}");
   }
}

fn take_place(image: &Image<'static>, ix: &LazyIndex<'_>) -> Done {
   show_phoenix_page(image, ix)?;
   if !gpui::locate(ix) {
      return Ok(());
   }
   gpui::locate_select(ix);
   gpui::hosted::locate(ix);
   let page_at = hook_section(image, ix)?;
   let place = match add_rows(image, ix, page_at) {
      Ok(()) => Place::OwnRows,
      Err(err) => {
         log::warn!("desktop settings: {err}, Velacord takes over Phoenix's page");
         rename_phoenix(image, ix)?;
         Place::PhoenixPage
      },
   };
   PLACE.get_or_init(|| place);
   log::info!(
      "desktop settings: page {} is {}",
      phoenix(),
      if place == Place::OwnRows {
         "still Phoenix, Velacord has its own rows"
      } else {
         "Velacord"
      }
   );
   Ok(())
}

fn show_phoenix_page(image: &Image<'static>, ix: &LazyIndex<'_>) -> Done {
   let guards = get("locate::settings_visibility", || {
      locate::settings_visibility(ix)
   })?;
   for guard in guards {
      PHOENIX.store(guard.page(), Ordering::Release);
      let written = if matches!(Isa::HOST, Isa::X86_64 { .. }) {
         unsafe { image.write_code(guard.imm8(), &[guard.span - 1]) }
      } else if let Some(compare) = image.read_u32(guard.cmp) {
         let lowered = guard.lowered(compare);
         unsafe { image.write_code(guard.cmp, &lowered.to_le_bytes()) }
      } else {
         log::warn!("desktop settings: no code at {:#x}", guard.cmp);
         continue;
      };
      if let Err(err) = written {
         log::warn!(
            "desktop settings: page {} stays hidden: {err}",
            guard.page()
         );
      }
   }
   Ok(())
}

fn rename_phoenix(image: &Image<'static>, ix: &LazyIndex<'_>) -> Done {
   let label = get("locate::settings_label", || locate::settings_label(ix))?;
   let names: [(usize, &[u8; 7]); 2] = [(label.name, b"Vela   "), (label.id.brand, b"VELA   ")];
   for (at, name) in names {
      unsafe { image.write_code(at, name) }.map_err(|err| format!("renaming the page: {err}"))?;
   }
   Ok(())
}

fn hook_section(image: &Image<'static>, ix: &LazyIndex<'_>) -> Done<usize> {
   const WHAT: &str = "desktop settings, page";
   let section = get("locate::settings_section", || locate::settings_section(ix))?;
   PAGE_AT.get_or_init(|| section.page_at);
   let hooked = unsafe {
      match section.args {
         SectionArgs::Direct => SECTION.at_builder(image, section.draw, draw_section, WHAT),
         SectionArgs::Captured => {
            BOXED_SECTION.at_builder(image, section.draw, draw_boxed_section, WHAT)
         },
      }
   };
   sure(hooked, "Velacord has no place for its page")?;
   log::info!(
      "desktop settings: hooked section render @ {:#x} (page offset {:#x})",
      section.draw,
      section.page_at
   );
   Ok(section.page_at)
}

const fn fits(entry: usize, click: usize) -> bool {
   entry <= LARGEST_ENTRY && click <= LARGEST_CLICK
}

fn add_rows(image: &Image<'static>, ix: &LazyIndex<'_>, page_at: usize) -> Done {
   let rows = get("locate::settings_sidebar_rows", || {
      locate::settings_sidebar_rows(ix, page_at)
   })?;
   let changed = get("locate::settings_page_changed", || {
      locate::settings_page_changed(ix, page_at)
   })?;
   let click = [8, 16].map(|at| image.read_usize(rows.row.click.vtable + at));
   let [Some(size), Some(align)] = click else {
      return Err("the click of Log Out can't be read".to_owned());
   };
   if !fits(rows.row.bytes, size) {
      return Err(format!(
         "sidebar rows of {:#x} bytes with a click of {size:#x} are too large",
         rows.row.bytes
      ));
   }
   if let Push::Call(push) = rows.push {
      ix.hookable(push)?;
   }
   ix.hookable(changed)?;
   let row = sret_wrap(rows.row.build)?;
   let pages = get("locate::settings_page_select", || {
      locate::settings_page_select(ix, page_at, changed)
   })?;
   let growing = match rows.push {
      Push::Inline { grow } => {
         Some(Growing {
            grow:  function_at(grow),
            bytes: rows.row.bytes,
         })
      },
      Push::Call(_) => None,
   };
   let category = match add_category(image, ix, &rows, [size, align]) {
      Err(err) if growing.is_some() => return Err(err),
      category => {
         category
            .inspect_err(|err| log::warn!("desktop settings: {err}, Velacord gets one row"))
            .ok()
      },
   };
   ROWS.get_or_init(|| {
      Rows {
         row: function_at(row),
         set_page: function_at(pages.set_page),
         icon: rows.row.gear,
         click: RcFnVtbl::sized(row_clicked as *const c_void, size, align),
         click_offset: rows.row.click.at,
         log_out: rows.row.click.vtable,
         growing,
         category,
      }
   });
   let watched =
      unsafe { PAGE_CHANGED.at_entry(image, changed, page_changed, "desktop settings, new page") };
   sure(watched, "Velacord's rows would never close")?;
   if let Err(err) = ix.hookable(pages.click_row) {
      log::warn!("desktop settings: {err}, Phoenix's own row stays under Velacord");
   } else {
      unsafe { CLICK_ROW.at_entry(image, pages.click_row, click_row, "desktop settings, rows") };
   }
   if let Push::Call(push) = rows.push {
      let hooked = unsafe { PUSH.at_entry(image, push, push_entry, "desktop settings, sidebar") };
      sure(hooked, "the sidebar takes no rows")?;
   }
   log::info!(
      "desktop settings: sidebar rows through {:x?}, page changes @ {changed:#x}",
      rows.push
   );
   let beside = unselect_others(image, ix, &rows)
      .map_err(|err| format!("{err}, the active page stays selected beside Velacord"))
      .and_then(|()| {
         own_title(image, ix, page_at)
            .map_err(|err| format!("{err}, the active page's title stays beside Velacord"))
      });
   if let Err(err) = beside {
      log::warn!("desktop settings: {err}");
   }
   Ok(())
}

fn add_category(
   image: &Image<'static>,
   ix: &LazyIndex<'_>,
   rows: &SidebarRows,
   [size, align]: [usize; 2],
) -> Done<Category> {
   let category = get("locate::settings_sidebar_group", || {
      locate::settings_sidebar_group(ix, rows)
   })?;
   ix.hookable(category.heading)?;
   let hooked = unsafe {
      HEADING.at_builder(
         image,
         category.heading,
         draw_heading,
         "desktop settings, categories",
      )
   };
   sure(hooked, "Velacord has no category of its own")?;
   let clicks: [unsafe extern "C" fn(*const u64, *const c_void, Any, Any); PAGES] = [
      page_clicked::<0>,
      page_clicked::<1>,
      page_clicked::<2>,
      page_clicked::<3>,
      page_clicked::<4>,
   ];
   Ok(Category {
      after:     category.experience.at,
      kind:      category.experience.kind,
      separator: category.separator,
      icons:     category.icons,
      clicks:    clicks.map(|click| RcFnVtbl::sized(click as *const c_void, size, align)),
      list_at:   category.list_at,
   })
}

fn unselect_others(image: &Image<'static>, ix: &LazyIndex<'_>, rows: &SidebarRows) -> Done {
   const ARGUMENTS: usize = 5;
   ix.hookable(rows.draw)?;
   if let Some(more) = rows.stack_args.filter(|&count| count > ARGUMENTS) {
      return Err(format!("the sidebar takes {more} arguments"));
   }
   hook_selected(image, ix, rows)?;
   let hooked = unsafe {
      SIDEBAR.at_builder(
         image,
         rows.draw,
         draw_sidebar,
         "desktop settings, whole sidebar",
      )
   };
   sure(hooked, "the sidebar is out of reach")?;
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::watch(crate::redraw::Target::Settings);
   Ok(())
}

fn hook_selected(image: &Image<'static>, ix: &LazyIndex<'_>, rows: &SidebarRows) -> Done {
   const WHAT: &str = "desktop settings, selected page";
   let is_hooked = match (ix.hookable(rows.selected.map), rows.selected.slot) {
      (Ok(_), _) => unsafe { SELECTED.at_entry(image, rows.selected.map, selected, WHAT) },
      (Err(_), Some(slot)) => unsafe { SELECTED.at_slot(slot, selected, WHAT) },
      (Err(_), None) if matches!(Isa::HOST, Isa::Aarch64) => {
         let call = image
            .read_u32(rows.selected.call)
            .filter(|&word| SelectedCall::is_call(word))
            .ok_or_else(|| format!("no call at {:#x}", rows.selected.call))?;
         SELECTED_CALL.get_or_init(|| {
            SelectedCall {
               at: rows.selected.call,
               call,
               replaced: Flag::off(),
            }
         });
         return Ok(());
      },
      (Err(err), None) => return Err(err),
   };
   if is_hooked {
      Ok(())
   } else {
      Err("the selected page is out of reach".into())
   }
}

impl SelectedCall {
   const NO_PAGE: u32 = 0x5280_0000 | ((u8::MAX as u32) << 5);

   const fn is_call(word: u32) -> bool {
      word >> 26 == 0b10_0101
   }

   fn answer_nothing(&self, nothing: bool) {
      let Some(state) = phoenix_runtime::state().filter(|_| self.replaced.turn(nothing)) else {
         return;
      };
      let word = if nothing { Self::NO_PAGE } else { self.call };
      if let Err(err) = unsafe { state.image.write_code(self.at, &word.to_le_bytes()) } {
         log::warn!("desktop settings: the selected page stays as it is: {err}");
      }
   }
}

fn own_title(image: &Image<'static>, ix: &LazyIndex<'_>, page_at: usize) -> Done {
   let title = get("locate::settings_title", || {
      locate::settings_title(ix, page_at)
   })?;
   let translate = sret_wrap(title.name.translate)?;
   TRANSLATE.get_or_init(|| function_at(translate));
   let hooked = if matches!(Isa::HOST, Isa::X86_64 { .. }) {
      unsafe {
         NAME.at_call(
            image,
            title.name.call,
            name_when_open,
            "desktop settings, title",
         )
      }
   } else {
      hook_header(image, ix, &title)?
   };
   sure(hooked, "the title is out of reach")
}

fn hook_header(image: &Image<'static>, ix: &LazyIndex<'_>, title: &SettingsTitle) -> Done<bool> {
   ix.hookable(title.name.func)?;
   ix.hookable(title.header.draw)?;
   HEADER_PAGE.get_or_init(|| title.header.page);
   Ok(unsafe {
      NAME.at_builder(
         image,
         title.name.func,
         name_in_header,
         "desktop settings, page name",
      ) && HEADER.at_builder(
         image,
         title.header.draw,
         draw_header,
         "desktop settings, header",
      )
   })
}

unsafe fn velacord_name(out: Any) -> Any {
   const FIRST: u64 = 0x5355_4E42_4952_4400;
   let tab = gpui::selected_tab();
   let (id, title) = (tab.id(), tab.title());
   let untranslated = Untranslated {
      text: title.as_ptr(),
      len:  title.len(),
      one:  1,
      zero: 0,
   };
   let hash = FIRST + tab as u64;
   unsafe { TRANSLATE.wait()(out, id.as_ptr(), id.len(), hash, &raw const untranslated) }
}

unsafe extern "C" fn name_when_open(out: Any, page: u8) -> Any {
   unsafe {
      if OPEN.is_on() {
         velacord_name(out)
      } else {
         NAME.function()(out, page)
      }
   }
}

unsafe extern "C" fn name_in_header(out: Any, page: u8) -> Any {
   unsafe {
      if TITLED.get() == Some(page) {
         velacord_name(out)
      } else {
         NAME.function()(out, page)
      }
   }
}

unsafe extern "C" fn draw_header(out: Any, a: usize, b: usize, c: usize, d: usize) -> Any {
   let known = HEADER_PAGE.get().filter(|_| OPEN.is_on());
   let page = known.and_then(|known| {
      let argument = *[a, b, c, d].get(known.argument)?;
      if known.is_page {
         Some(argument.to_le_bytes()[0])
      } else {
         unsafe { page_of(ptr::with_exposed_provenance(argument)) }
      }
   });
   TITLED.set(page);
   let drawn = unsafe { HEADER.function()(out, a, b, c, d) };
   TITLED.set(None);
   drawn
}

unsafe extern "C" fn draw_sidebar(
   out: *mut RawAnyElement,
   state: Any,
   data: Any,
   window: Any,
   cx: Any,
) -> *mut RawAnyElement {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   unsafe {
      crate::redraw::capture(crate::redraw::Target::Settings, window);
   }
   PAST_CATEGORY.set(false);
   NEXT_HEADING.set(ptr::null_mut());
   if MOVE_TO_PHOENIX.turn(false) {
      unsafe { move_to_phoenix(state, cx) };
   }
   let open = OPEN.is_on();
   if let Some(call) = SELECTED_CALL.get() {
      call.answer_nothing(open);
   }
   NOTHING_SELECTED.set(open);
   let drawn = unsafe { SIDEBAR.function()(out, state, data, window, cx) };
   NOTHING_SELECTED.set(false);
   drawn
}

unsafe extern "C" fn selected(page: u8) -> u8 {
   if NOTHING_SELECTED.get() {
      return u8::MAX;
   }
   unsafe { SELECTED.function()(page) }
}

unsafe fn move_to_phoenix(state: Any, cx: Any) {
   let page = unsafe { page_of(state) };
   if let Some(rows) = ROWS.get()
      && !cx.is_null()
      && page.is_some_and(|page| page != phoenix())
   {
      MOVING.set(true);
      unsafe { (rows.set_page)(state, phoenix(), cx) };
      MOVING.set(false);
   }
}

unsafe extern "C" fn click_row(state: Any, page: usize, cx: Any, spare: usize) -> usize {
   MOVE_TO_PHOENIX.turn(false);
   if OPEN.turn(false) {
      refresh();
      phoenix_runtime::offer_pending_restart();
   }
   unsafe { CLICK_ROW.function()(state, page, cx, spare) }
}

unsafe extern "C" fn page_changed(state: Any, cx: Any) -> usize {
   if !MOVING.get() && OPEN.turn(false) {
      phoenix_runtime::offer_pending_restart();
   }
   unsafe { PAGE_CHANGED.function()(state, cx) }
}

unsafe extern "C" fn draw_heading(out: *mut u8, heading: *const Heading) -> *mut u8 {
   let drawn = unsafe { HEADING.function()(out, heading) };
   let Some((rows, category)) = ROWS
      .get()
      .and_then(|rows| Some((rows, rows.category.as_ref()?)))
   else {
      return drawn;
   };
   if heading.addr() == category.after {
      PAST_CATEGORY.set(true);
   } else if PAST_CATEGORY.replace(false) {
      if let (Some(at), Some(growing)) = (category.list_at, &rows.growing) {
         let list = out.wrapping_offset(at);
         guarded(|| rows.add_velacord(|entry| unsafe { growing.push(list, entry) }));
      } else {
         NEXT_HEADING.set(out);
      }
   }
   drawn
}

unsafe extern "C" fn push_entry(list: *mut u8, entry: *mut u8) {
   let push = PUSH.function();
   if let Some(rows) = ROWS.get() {
      let ours_first = if rows.category.is_some() {
         let next = NEXT_HEADING.get() == entry;
         if next {
            NEXT_HEADING.set(ptr::null_mut());
         }
         next
      } else {
         unsafe { word_at(entry, rows.click_offset) == rows.log_out }
      };
      if ours_first {
         guarded(|| rows.add_velacord(|entry| unsafe { push(list, entry) }));
      }
   }
   unsafe { push(list, entry) }
}

impl Growing {
   unsafe fn push(&self, list: *mut u8, entry: *const u8) {
      let mut held = unsafe { Parts::at(list) };
      if held.len > held.cap || held.len > MOST_ROWS {
         log::warn!(
            "desktop settings: the sidebar says it has {} rows, Velacord adds none",
            held.len
         );
         return;
      }
      unsafe {
         if held.len == held.cap {
            (self.grow)(list);
            held = Parts::at(list);
         }
         let free = held.start().add(held.len * self.bytes);
         ptr::copy_nonoverlapping(entry, free, self.bytes);
         held.len += 1;
         held.write(list);
      }
   }
}

type Entry = Scratch<LARGEST_ENTRY>;

impl Rows {
   fn add_velacord(&self, push: impl Fn(*mut u8)) {
      let Some(category) = &self.category else {
         return push(
            self
               .entry(Tab::General, self.icon, &self.click, OPEN.is_on())
               .as_mut_ptr(),
         );
      };
      push(category.heading().as_mut_ptr());
      let pages = Tab::ALL
         .into_iter()
         .zip(category.icons)
         .zip(&category.clicks);
      for ((tab, icon), click) in pages.filter(|((tab, _), _)| tab.shown()) {
         let selected = OPEN.is_on() && gpui::selected_tab() == tab;
         push(self.entry(tab, icon, click, selected).as_mut_ptr());
      }
      let mut separator = Entry::zeroed();
      separator.put(0, category.separator);
      push(separator.as_mut_ptr());
   }

   fn entry(&self, tab: Tab, icon: u16, click: &RcFnVtbl, selected: bool) -> Entry {
      let mut entry = Entry::zeroed();
      let captured = Scratch::<LARGEST_CLICK>::zeroed();
      let label = SharedString::from_static(tab.title());
      let id = tab.id();
      unsafe {
         (self.row)(
            entry.as_mut_ptr(),
            id.as_ptr(),
            id.len(),
            &raw const label,
            icon,
            selected,
            false,
            captured.as_ptr(),
         );
      }
      entry.put(self.click_offset, ptr::from_ref(click));
      entry
   }
}

impl Category {
   fn heading(&self) -> Entry {
      const KEY: &str = "VELACORD_SETTINGS_SECTION\0";
      const TITLE: &str = "Velacord Settings\0";
      let heading = Heading {
         kind:     self.kind,
         key:      KEY.as_ptr(),
         key_len:  KEY.len() - 1,
         text:     TITLE.as_ptr(),
         text_len: TITLE.len() - 1,
         hash:     0x5355_4E42_4752_4F55,
      };
      let mut entry = Entry::zeroed();
      unsafe { HEADING.function()(entry.as_mut_ptr(), &raw const heading) };
      entry
   }
}

unsafe extern "C" fn page_clicked<const PAGE: usize>(
   _captured: *const u64,
   _event: *const c_void,
   _window: Any,
   _app: Any,
) {
   gpui::select_tab(Tab::ALL[PAGE]);
   open();
   crate::modal::force_redraw();
}

unsafe extern "C" fn row_clicked(
   _captured: *const u64,
   _event: *const c_void,
   _window: Any,
   _app: Any,
) {
   open();
}

fn open() {
   MOVE_TO_PHOENIX.turn(true);
   OPEN.turn(true);
   refresh();
   crate::accessories::invalidate_discord_windows();
}

unsafe fn velacord_drawn(out: *mut RawAnyElement, state: Any, window: Any, cx: Any) -> bool {
   let app = if cx.is_null() {
      ptr::null_mut()
   } else {
      unsafe { cx.cast::<Any>().read() }
   };
   unsafe {
      #[cfg(any(x86_desktop, target_os = "macos"))]
      {
         crate::redraw::observe_app(app);
         crate::redraw::capture(crate::redraw::Target::Settings, window);
      }
      crate::mana_theme::flush_pending(app);
   }
   if out.is_null() || state.is_null() {
      return false;
   }
   let ours = PLACE.get().is_some_and(|place| {
      match place {
         Place::OwnRows => OPEN.is_on(),
         Place::PhoenixPage => (unsafe { page_of(state) }) == Some(phoenix()),
      }
   });
   ours && guarded(|| gpui::render_velacord_page(out, window, app)) == Some(true)
}

unsafe extern "C" fn draw_section(
   out: *mut RawAnyElement,
   state: Any,
   data: Any,
   table: *const c_void,
   window: Any,
   cx: Any,
) -> *mut RawAnyElement {
   unsafe {
      if velacord_drawn(out, state, window, cx) {
         out
      } else {
         SECTION.function()(out, state, data, table, window, cx)
      }
   }
}

unsafe extern "C" fn draw_boxed_section(
   out: *mut RawAnyElement,
   span: u32,
   section: *const Section,
) -> *mut RawAnyElement {
   unsafe {
      let ours = section
         .as_ref()
         .is_some_and(|section| velacord_drawn(out, section.state, section.window, section.cx));
      if ours {
         out
      } else {
         BOXED_SECTION.function()(out, span, section)
      }
   }
}

#[cfg(test)]
mod tests {
   use std::cell::RefCell;

   use super::*;
   use crate::host::tests::{
      heap,
      open_bytes,
   };

   const BYTES: usize = 48;
   const CLICK_AT: usize = 40;

   thread_local! {
      static DRAWN: RefCell<Vec<(String, u16, bool)>> = const { RefCell::new(Vec::new()) };
   }

   unsafe extern "C" fn grow(list: *mut u8) {
      unsafe { heap().room(list, 4, BYTES, 8) }.expect("room");
   }

   unsafe extern "C" fn row(
      out: *mut u8,
      id: *const u8,
      len: usize,
      _label: *const SharedString,
      icon: u16,
      selected: bool,
      danger: bool,
      _click: *const u8,
   ) -> *mut u8 {
      let id = unsafe { crate::host::text_at(id, len) }.expect("an id");
      assert!(!danger);
      DRAWN.with_borrow_mut(|drawn| drawn.push((id.to_owned(), icon, selected)));
      unsafe { out.write(u8::try_from(icon).expect("a small icon")) };
      out
   }

   unsafe extern "C" fn set_page(_state: Any, _page: u8, _cx: Any) {}

   fn rows() -> Rows {
      Rows {
         row,
         set_page,
         icon: 7,
         click: RcFnVtbl::sized(row_clicked as *const c_void, 8, 8),
         click_offset: CLICK_AT,
         log_out: 0,
         growing: None,
         category: None,
      }
   }

   #[test]
   fn a_row_joins_a_full_list_and_keeps_the_others() {
      let growing = Growing { grow, bytes: BYTES };
      let rows = rows();
      let mut list = Parts::empty(8);
      let at = (&raw mut list).cast::<u8>();
      for _ in 0..5 {
         rows.add_velacord(|entry| unsafe { growing.push(at, entry) });
      }
      let held = unsafe { Parts::at(at) };
      assert_eq!((held.len, held.cap), (5, 8));
      let entries = unsafe { std::slice::from_raw_parts(held.start(), 5 * BYTES) };
      for entry in entries.chunks_exact(BYTES) {
         assert_eq!(entry[0], 7);
         let click = unsafe { word_at(entry.as_ptr(), CLICK_AT) };
         assert_eq!(click, (&raw const rows.click).addr());
      }
      unsafe { heap().free(held.start(), held.cap * BYTES, 8) };
      assert_eq!(open_bytes(), 0);
      let drawn = DRAWN.take();
      assert_eq!(drawn.len(), 5);
      assert_eq!(drawn[0], ("velacord-settings".to_owned(), 7, false));
   }

   #[test]
   fn a_broken_list_is_left_alone() {
      let growing = Growing { grow, bytes: BYTES };
      for (cap, len) in [(1, 2), (MOST_ROWS + 9, MOST_ROWS + 1)] {
         let broken = Parts { cap, ptr: 8, len };
         let mut list = broken;
         unsafe { growing.push((&raw mut list).cast(), [0; BYTES].as_ptr()) };
         assert_eq!(list, broken);
      }
   }

   #[test]
   fn arm_calls_are_told_apart_and_answered_with_no_page() {
      assert!(SelectedCall::is_call(0x9400_1234));
      assert!(SelectedCall::is_call(0x97FF_FFFF));
      assert!(!SelectedCall::is_call(0x1400_1234));
      assert!(!SelectedCall::is_call(0xD65F_03C0));
      assert_eq!(SelectedCall::NO_PAGE, 0x5280_1FE0);
   }

   #[test]
   fn a_page_is_only_read_from_a_state() {
      PAGE_AT.get_or_init(|| 3);
      let state = [0_u8, 0, 0, 24];
      assert_eq!(unsafe { page_of(state.as_ptr().cast()) }, Some(24));
      assert_eq!(unsafe { page_of(ptr::null()) }, None);
   }

   #[test]
   fn only_rows_that_fit_our_copy_are_taken() {
      assert!(fits(LARGEST_ENTRY, LARGEST_CLICK));
      assert!(!fits(LARGEST_ENTRY + 1, 8));
      assert!(!fits(8, LARGEST_CLICK + 1));
   }
}
