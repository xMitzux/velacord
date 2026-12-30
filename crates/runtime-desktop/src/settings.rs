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
      ArgsOfSection,
      PageArg,
      Push,
      RowsOfSidebar,
      TitleInSettings,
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
      ClosureTable,
      RawElement,
      Scratch,
      Tab,
      TextRef,
   },
   host::{
      Parts,
      nth_word,
   },
   located::{
      LazyMap,
      get,
   },
   redraw::{
      Target,
      redraw_somehow,
   },
   switches::Flag,
   with_result_place,
};

const LARGEST_ENTRY: usize = 0x200;
const LARGEST_CLICK: usize = 0x40;
const MOST_ROWS: usize = 0x400;
const PAGES: usize = Tab::COUNT;

type Any = *mut c_void;
type SectionCall = unsafe extern "C" fn(
   out: *mut RawElement,
   state: Any,
   data: Any,
   table: *const c_void,
   window: Any,
   cx: Any,
) -> *mut RawElement;
type BoxedSectionCall =
   unsafe extern "C" fn(*mut RawElement, u32, *const Section) -> *mut RawElement;
type SidebarCall = unsafe extern "C" fn(
   out: *mut RawElement,
   state: Any,
   data: Any,
   window: Any,
   cx: Any,
) -> *mut RawElement;
type PageChangedCall = unsafe extern "C" fn(Any, Any) -> usize;
type SetPageCall = unsafe extern "C" fn(state: Any, page: u8, cx: Any);
type ClickRowCall = unsafe extern "C" fn(state: Any, page: usize, cx: Any, spare: usize) -> usize;
type SelectedEntry = unsafe extern "C" fn(u8) -> u8;
type PushCall = unsafe extern "C" fn(list: *mut u8, entry: *mut u8);
type GrowCall = unsafe extern "C" fn(list: *mut u8);
type HeadingCall = unsafe extern "C" fn(*mut u8, *const Heading) -> *mut u8;
type RowCall = unsafe extern "C" fn(
   out: *mut u8,
   id: *const u8,
   id_length: usize,
   label: *const TextRef,
   icon: u16,
   selected: bool,
   danger: bool,
   click: *const u8,
) -> *mut u8;
type NameEntry = unsafe extern "C" fn(out: Any, page: u8) -> Any;
type HeaderCall = unsafe extern "C" fn(Any, usize, usize, usize, usize) -> Any;
type TranslateEntry = unsafe extern "C" fn(
   out: Any,
   key: *const u8,
   key_bytes: usize,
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
   kind:        usize,
   key:         *const u8,
   key_bytes:   usize,
   text:        *const u8,
   text_length: usize,
   hash:        u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
   OwnRows,
   PhoenixPage,
}

struct Growing {
   grow:  GrowCall,
   bytes: usize,
}

struct Category {
   after:     usize,
   kind:      usize,
   separator: u32,
   icons:     [u16; PAGES],
   clicks:    [ClosureTable; PAGES],
   list_at:   Option<isize>,
}

struct Rows {
   row:          RowCall,
   set_page:     SetPageCall,
   icon:         u16,
   click:        ClosureTable,
   click_offset: usize,
   log_out:      usize,
   growing:      Option<Growing>,
   category:     Option<Category>,
}

struct ChosenCall {
   at:       usize,
   call:     u32,
   replaced: Flag,
}

static SECTION: Original<SectionCall> = Original::new();
static BOXED_SECTION: Original<BoxedSectionCall> = Original::new();
static SIDEBAR: Original<SidebarCall> = Original::new();
static PAGE_CHANGED: Original<PageChangedCall> = Original::new();
static CLICK_ROW: Original<ClickRowCall> = Original::new();
static PUSH: Original<PushCall> = Original::new();
static HEADING: Original<HeadingCall> = Original::new();
static NAME: Original<NameEntry> = Original::new();
static HEADER: Original<HeaderCall> = Original::new();
static SELECTED: Original<SelectedEntry> = Original::new();

static PLACE: OnceLock<Place> = OnceLock::new();
static PAGE_SPOT: OnceLock<usize> = OnceLock::new();
static ROWS: OnceLock<Rows> = OnceLock::new();
static TRANSLATE: OnceLock<TranslateEntry> = OnceLock::new();
static HEADER_PAGE: OnceLock<PageArg> = OnceLock::new();
static CHOSEN_CALL: OnceLock<ChosenCall> = OnceLock::new();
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

pub fn has_own_pages() -> bool {
   PLACE.get() == Some(&Place::OwnRows) && ROWS.get().is_some_and(|rows| rows.category.is_some())
}

pub fn refresh() {
   redraw_somehow(&[Target::Settings]);
}

type Done<T = ()> = Result<T, String>;

fn sure(hooked: bool, otherwise: &str) -> Done {
   hooked.then_some(()).ok_or_else(|| otherwise.to_owned())
}

fn phoenix() -> u8 {
   PHOENIX.load(Ordering::Acquire)
}

unsafe fn page_behind(state: *const c_void) -> Option<u8> {
   let at = *PAGE_SPOT.get()?;
   (!state.is_null()).then(|| unsafe { state.cast::<u8>().add(at).read() })
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   if let Err(err) = take_place(image, ix) {
      log::warn!("trouble with the settings pages: {err}");
   }
}

fn take_place(image: &Image<'static>, ix: &LazyMap<'_>) -> Done {
   show_phoenix_page(image, ix)?;
   if !gpui::locate(ix) {
      return Ok(());
   }
   gpui::find_select_parts(ix);
   gpui::hosted::locate(ix);
   let page_at = watch_section(image, ix)?;
   let place = match append_rows(image, ix, page_at) {
      Ok(()) => Place::OwnRows,
      Err(err) => {
         log::warn!("desktop settings: {err}, Velacord takes over Phoenix's page");
         rename_phoenix(image, ix)?;
         Place::PhoenixPage
      },
   };
   PLACE.get_or_init(|| place);
   log::info!(
      "settings: page {} is now {}",
      phoenix(),
      if place == Place::OwnRows {
         "still Phoenix, Velacord has its own rows"
      } else {
         "Velacord"
      }
   );
   Ok(())
}

fn show_phoenix_page(image: &Image<'static>, ix: &LazyMap<'_>) -> Done {
   let guards = get("locate::sight_in_settings", || {
      locate::sight_in_settings(ix)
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

fn rename_phoenix(image: &Image<'static>, ix: &LazyMap<'_>) -> Done {
   let label = get("locate::label_in_settings", || {
      locate::label_in_settings(ix)
   })?;
   let names: [(usize, &[u8; 7]); 2] = [(label.name, b"Vela   "), (label.id.brand, b"VELA   ")];
   for (at, name) in names {
      unsafe { image.write_code(at, name) }.map_err(|err| format!("renaming the page: {err}"))?;
   }
   Ok(())
}

fn watch_section(image: &Image<'static>, ix: &LazyMap<'_>) -> Done<usize> {
   const WHAT: &str = "settings, a page";
   let section = get("locate::section_in_settings", || {
      locate::section_in_settings(ix)
   })?;
   PAGE_SPOT.get_or_init(|| section.page_at);
   let hooked = unsafe {
      match section.args {
         ArgsOfSection::Direct => SECTION.at_builder(image, section.draw, draw_section, WHAT),
         ArgsOfSection::Captured => {
            BOXED_SECTION.at_builder(image, section.draw, draw_boxed_section, WHAT)
         },
      }
   };
   sure(hooked, "Velacord has no place for its page")?;
   log::info!(
      "settings: following sections at {:#x} (page offset {:#x})",
      section.draw,
      section.page_at
   );
   Ok(section.page_at)
}

const fn fits(entry: usize, click: usize) -> bool {
   entry <= LARGEST_ENTRY && click <= LARGEST_CLICK
}

fn append_rows(image: &Image<'static>, ix: &LazyMap<'_>, page_at: usize) -> Done {
   let rows = get("locate::rows_in_sidebar", || {
      locate::rows_in_sidebar(ix, page_at)
   })?;
   let changed = get("locate::settings_page_changed", || {
      locate::page_switched(ix, page_at)
   })?;
   let click = [8, 16].map(|at| image.one_word_from(rows.row.click.vtable + at));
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
   let row = with_result_place(rows.row.build)?;
   let pages = get("locate::settings_page_select", || {
      locate::select_on_page(ix, page_at, changed)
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
         click: ClosureTable::sized(row_clicked as *const c_void, size, align),
         click_offset: rows.row.click.at,
         log_out: rows.row.click.vtable,
         growing,
         category,
      }
   });
   let watched =
      unsafe { PAGE_CHANGED.at_entry(image, changed, page_changed, "settings, another page") };
   sure(watched, "Velacord's rows would never close")?;
   if let Err(err) = ix.hookable(pages.click_row) {
      log::warn!("settings: {err}, Phoenix keeps its row below Velacord");
   } else {
      unsafe { CLICK_ROW.at_entry(image, pages.click_row, click_row, "settings, its rows") };
   }
   if let Push::Call(push) = rows.push {
      let hooked = unsafe { PUSH.at_entry(image, push, push_entry, "settings, the side") };
      sure(hooked, "the sidebar takes no rows")?;
   }
   log::info!(
      "settings: rows at the side through {:x?}, pages change at {changed:#x}",
      rows.push
   );
   let beside = unselect_others(image, ix, &rows)
      .map_err(|err| format!("{err}, so two pages look selected"))
      .and_then(|()| {
         own_title(image, ix, page_at).map_err(|err| format!("{err}, so two titles show"))
      });
   if let Err(err) = beside {
      log::warn!("trouble with the settings pages: {err}");
   }
   Ok(())
}

fn add_category(
   image: &Image<'static>,
   ix: &LazyMap<'_>,
   rows: &RowsOfSidebar,
   [size, align]: [usize; 2],
) -> Done<Category> {
   let category = get("locate::group_in_settings_sidebar", || {
      locate::group_in_settings_sidebar(ix, rows)
   })?;
   ix.hookable(category.heading)?;
   let hooked = unsafe {
      HEADING.at_builder(
         image,
         category.heading,
         draw_heading,
         "settings, its categories",
      )
   };
   sure(hooked, "Velacord has no category of its own")?;
   let clicks: [unsafe extern "C" fn(*const u64, *const c_void, Any, Any); PAGES] = [
      hit_page::<0>,
      hit_page::<1>,
      hit_page::<2>,
      hit_page::<3>,
      hit_page::<4>,
   ];
   Ok(Category {
      after:     category.experience.at,
      kind:      category.experience.kind,
      separator: category.separator,
      icons:     category.icons,
      clicks:    clicks.map(|click| ClosureTable::sized(click as *const c_void, size, align)),
      list_at:   category.list_at,
   })
}

fn unselect_others(image: &Image<'static>, ix: &LazyMap<'_>, rows: &RowsOfSidebar) -> Done {
   const ARGUMENTS: usize = 5;
   ix.hookable(rows.draw)?;
   if let Some(more) = rows.stack_args.filter(|&count| count > ARGUMENTS) {
      return Err(format!("{more} arguments for the sidebar"));
   }
   watch_selected(image, ix, rows)?;
   let hooked = unsafe {
      SIDEBAR.at_builder(
         image,
         rows.draw,
         draw_sidebar,
         "desktop settings, whole sidebar",
      )
   };
   sure(hooked, "the sidebar can't be reached")?;
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::watch(crate::redraw::Target::Settings);
   Ok(())
}

fn watch_selected(image: &Image<'static>, ix: &LazyMap<'_>, rows: &RowsOfSidebar) -> Done {
   const WHAT: &str = "settings, the chosen page";
   let is_hooked = match (ix.hookable(rows.selected.map), rows.selected.slot) {
      (Ok(_), _) => unsafe { SELECTED.at_entry(image, rows.selected.map, selected, WHAT) },
      (Err(_), Some(slot)) => unsafe { SELECTED.at_slot(slot, selected, WHAT) },
      (Err(_), None) if matches!(Isa::HOST, Isa::Aarch64) => {
         let call = image
            .read_u32(rows.selected.call)
            .filter(|&word| ChosenCall::is_call(word))
            .ok_or_else(|| format!("no call at {:#x}", rows.selected.call))?;
         CHOSEN_CALL.get_or_init(|| {
            ChosenCall {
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
      Err("the chosen page can't be reached".into())
   }
}

impl ChosenCall {
   const WITHOUT_PAGE: u32 = 0x5280_0000 | ((u8::MAX as u32) << 5);

   const fn is_call(word: u32) -> bool {
      word >> 26 == 0b10_0101
   }

   fn answer_nothing(&self, nothing: bool) {
      let word = if nothing {
         Self::WITHOUT_PAGE
      } else {
         self.call
      };
      let written = phoenix_runtime::state()
         .filter(|_| self.replaced.turn(nothing))
         .map(|state| unsafe { state.image.write_code(self.at, &word.to_le_bytes()) });
      if let Some(Err(err)) = written {
         log::warn!("desktop settings: the selected page stays as it is: {err}");
      }
   }
}

fn own_title(image: &Image<'static>, ix: &LazyMap<'_>, page_at: usize) -> Done {
   let title = get("locate::title_in_settings", || {
      locate::title_in_settings(ix, page_at)
   })?;
   let translate = with_result_place(title.name.translate)?;
   TRANSLATE.get_or_init(|| function_at(translate));
   let hooked = if matches!(Isa::HOST, Isa::X86_64 { .. }) {
      unsafe {
         NAME.at_call(
            image,
            title.name.call,
            name_when_open,
            "settings, its title",
         )
      }
   } else {
      watch_header(image, ix, &title)?
   };
   sure(hooked, "the title can't be reached")
}

fn watch_header(image: &Image<'static>, ix: &LazyMap<'_>, title: &TitleInSettings) -> Done<bool> {
   ix.hookable(title.name.func)?;
   ix.hookable(title.header.draw)?;
   HEADER_PAGE.get_or_init(|| title.header.page);
   Ok(unsafe {
      NAME.at_builder(
         image,
         title.name.func,
         name_in_header,
         "settings, name of the page",
      ) && HEADER.at_builder(
         image,
         title.header.draw,
         draw_header,
         "settings, top of the page",
      )
   })
}

unsafe fn velacord_name(out: Any) -> Any {
   const FIRST: u64 = 0x5355_4E42_4952_4400;
   let tab = gpui::chosen_tab();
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
      if known.shows_page {
         Some(argument.to_le_bytes()[0])
      } else {
         unsafe { page_behind(ptr::with_exposed_provenance(argument)) }
      }
   });
   TITLED.set(page);
   let drawn = unsafe { HEADER.function()(out, a, b, c, d) };
   TITLED.set(None);
   drawn
}

unsafe extern "C" fn draw_sidebar(
   out: *mut RawElement,
   state: Any,
   data: Any,
   window: Any,
   cx: Any,
) -> *mut RawElement {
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
   if let Some(call) = CHOSEN_CALL.get() {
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
   let page = unsafe { page_behind(state) };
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
      phoenix_runtime::propose_waiting_restart();
   }
   unsafe { CLICK_ROW.function()(state, page, cx, spare) }
}

unsafe extern "C" fn page_changed(state: Any, cx: Any) -> usize {
   if !MOVING.get() && OPEN.turn(false) {
      phoenix_runtime::propose_waiting_restart();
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
         unsafe { nth_word(entry, rows.click_offset) == rows.log_out }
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
      let pages = Tab::all().zip(category.icons).zip(&category.clicks);
      for ((tab, icon), click) in pages.filter(|((tab, _), _)| tab.shown()) {
         let selected = OPEN.is_on() && gpui::chosen_tab() == tab;
         push(self.entry(tab, icon, click, selected).as_mut_ptr());
      }
      let mut separator = Entry::zeroed();
      separator.put(0, category.separator);
      push(separator.as_mut_ptr());
   }

   fn entry(&self, tab: Tab, icon: u16, click: &ClosureTable, selected: bool) -> Entry {
      let mut entry = Entry::zeroed();
      let captured = Scratch::<LARGEST_CLICK>::zeroed();
      let label = TextRef::from_static(tab.title());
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
         kind:        self.kind,
         key:         KEY.as_ptr(),
         key_bytes:   KEY.len() - 1,
         text:        TITLE.as_ptr(),
         text_length: TITLE.len() - 1,
         hash:        0x5355_4E42_4752_4F55,
      };
      let mut entry = Entry::zeroed();
      unsafe { HEADING.function()(entry.as_mut_ptr(), &raw const heading) };
      entry
   }
}

unsafe extern "C" fn hit_page<const PAGE: usize>(
   _captured: *const u64,
   _event: *const c_void,
   _window: Any,
   _app: Any,
) {
   gpui::choose_tab(Tab::nth(PAGE));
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
   crate::accessories::redraw_all_windows();
}

unsafe fn velacord_drawn(out: *mut RawElement, state: Any, window: Any, cx: Any) -> bool {
   let app = if cx.is_null() {
      ptr::null_mut()
   } else {
      unsafe { cx.cast::<Any>().read() }
   };
   unsafe {
      #[cfg(any(x86_desktop, target_os = "macos"))]
      {
         crate::redraw::watch_app(app);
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
         Place::PhoenixPage => (unsafe { page_behind(state) }) == Some(phoenix()),
      }
   });
   ours && guarded(|| gpui::render_velacord_page(out, window, app)) == Some(true)
}

unsafe extern "C" fn draw_section(
   out: *mut RawElement,
   state: Any,
   data: Any,
   table: *const c_void,
   window: Any,
   cx: Any,
) -> *mut RawElement {
   unsafe {
      if velacord_drawn(out, state, window, cx) {
         out
      } else {
         SECTION.function()(out, state, data, table, window, cx)
      }
   }
}

unsafe extern "C" fn draw_boxed_section(
   out: *mut RawElement,
   span: u32,
   section: *const Section,
) -> *mut RawElement {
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
      _label: *const TextRef,
      icon: u16,
      selected: bool,
      danger: bool,
      _click: *const u8,
   ) -> *mut u8 {
      let id = unsafe { crate::host::words_at(id, len) }.expect("an id");
      assert!(!danger);
      DRAWN.with_borrow_mut(|drawn| drawn.push((id.to_owned(), icon, selected)));
      unsafe { out.write(u8::try_from(icon).expect("a tiny picture")) };
      out
   }

   unsafe extern "C" fn set_page(_state: Any, _page: u8, _cx: Any) {}

   fn rows() -> Rows {
      Rows {
         row,
         set_page,
         icon: 7,
         click: ClosureTable::sized(row_clicked as *const c_void, 8, 8),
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
         let click = unsafe { nth_word(entry.as_ptr(), CLICK_AT) };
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
      assert!(ChosenCall::is_call(0x9400_1234));
      assert!(ChosenCall::is_call(0x97FF_FFFF));
      assert!(!ChosenCall::is_call(0x1400_1234));
      assert!(!ChosenCall::is_call(0xD65F_03C0));
      assert_eq!(ChosenCall::WITHOUT_PAGE, 0x5280_1FE0);
   }

   #[test]
   fn a_page_is_only_read_from_a_state() {
      PAGE_SPOT.get_or_init(|| 3);
      let state = [0_u8, 0, 0, 24];
      assert_eq!(unsafe { page_behind(state.as_ptr().cast()) }, Some(24));
      assert_eq!(unsafe { page_behind(ptr::null()) }, None);
   }

   #[test]
   fn only_rows_that_fit_our_copy_are_taken() {
      assert!(fits(LARGEST_ENTRY, LARGEST_CLICK));
      assert!(!fits(LARGEST_ENTRY + 1, 8));
      assert!(!fits(8, LARGEST_CLICK + 1));
   }
}
