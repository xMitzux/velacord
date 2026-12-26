use std::{
   collections::{
      HashMap,
      VecDeque,
   },
   ffi::c_void,
   ptr,
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      RwLock,
      atomic::{
         AtomicU64,
         AtomicUsize,
         Ordering,
      },
      mpsc,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   ChoiceSpec,
   IconSpec,
   MenuTarget,
   WasmAction,
   WasmTab,
};
use phoenix_sigs::{
   layout,
   locate::{
      folder_menu::FolderMenu,
      menu::{
         ItemMenu,
         MenuLayout,
         SubmenuLayout,
         TargetMenu,
         icon_names,
      },
      stream_menu::StartMenu,
   },
};

use crate::{
   double_click,
   gpui::{
      self,
      RcFnVtbl,
      Scratch,
      SharedString,
   },
};

#[repr(C)]
pub struct RawMenuVec {
   cap: usize,
   ptr: *mut c_void,
   len: usize,
}

impl RawMenuVec {
   const fn empty() -> Self {
      Self {
         cap: 0,
         ptr: ptr::without_provenance_mut(align_of::<u64>()),
         len: 0,
      }
   }
}

type RawMenuItem = Scratch<{ layout::SCRATCH_CAP }>;

type BuildMenuFn = unsafe extern "C" fn(
   sret: *mut RawMenuVec,
   input: *const c_void,
   a2: usize,
   a3: usize,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut RawMenuVec;

type BuildTargetFn = unsafe extern "C" fn(
   sret: *mut c_void,
   id: u64,
   a2: usize,
   a3: usize,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut c_void;

type MenuRowsFn = unsafe extern "C" fn(
   sret: *mut c_void,
   items: *mut RawMenuVec,
   a2: usize,
   a3: usize,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut c_void;

type QualityRowsFn = unsafe extern "C" fn(*mut RawMenuVec, *mut c_void) -> *mut RawMenuVec;
type WatchedRowsFn =
   unsafe extern "C" fn(*mut RawMenuVec, usize, usize, usize) -> *mut RawMenuVec;
type StartMenuFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
type BoxRowsFn = unsafe extern "C" fn(*mut RawMenuVec) -> *mut c_void;
type FolderRowsFn = unsafe extern "C" fn(
   *mut RawMenuVec,
   usize,
   usize,
   usize,
   usize,
   usize,
) -> *mut RawMenuVec;
type FolderOpenFn =
   unsafe extern "C" fn(*mut RawMenuVec, usize, usize, *const u8, usize) -> *mut RawMenuVec;

type Text = [u64; 3];
type ItemPushFn = unsafe extern "C" fn(*mut RawMenuVec, *mut RawMenuItem);
type ItemNewFn =
   unsafe extern "C" fn(*mut RawMenuItem, *const u8, usize, *const Text) -> *mut RawMenuItem;
type TextFn = unsafe extern "C" fn(*mut Text, *const u8, usize) -> *mut Text;
type ItemSelectFn = unsafe extern "C" fn(
   out: *mut [usize; 3],
   handler: *const c_void,
   id: *const u8,
   a3: usize,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut [usize; 3];

type PropsNewFn = unsafe extern "C" fn(*mut u8, *const SharedString, u8, u8) -> *mut u8;
type WithIdFn =
   unsafe extern "C" fn(*mut RawMenuItem, *mut RawMenuItem, *const u8, usize) -> *mut RawMenuItem;
type WithIconFn = unsafe extern "C" fn(*mut RawMenuItem, *mut RawMenuItem, u16) -> *mut RawMenuItem;
type WithColorFn = unsafe extern "C" fn(*mut RawMenuItem, *mut RawMenuItem, u8) -> *mut RawMenuItem;
type VecPushFn = unsafe extern "C" fn(*mut RawMenuVec, *mut RawMenuItem);

struct MenuSymbols {
   orig_build:        Option<BuildMenuFn>,
   msg_ptr_offset:    usize,
   msg_id_offset:     usize,
   channel_id_offset: usize,
   props_new:         PropsNewFn,
   with_id:           WithIdFn,
   with_icon:         WithIconFn,
   with_color:        Option<WithColorFn>,
   vec_push:          VecPushFn,
   separator_tag:     Option<u64>,
   layout:            MenuLayout,
   id_offset:         Option<usize>,
   submenu:           Option<SubmenuLayout>,
}

unsafe impl Send for MenuSymbols {}
unsafe impl Sync for MenuSymbols {}

static MENU_SYMS: OnceLock<MenuSymbols> = OnceLock::new();

const TARGET_MENUS: usize = 4;
const CAMERA_MENU: usize = 3;
static ROWS_ORIG: [OnceLock<MenuRowsFn>; TARGET_MENUS] = [const { OnceLock::new() }; TARGET_MENUS];
static TARGET_ORIG: [OnceLock<BuildTargetFn>; TARGET_MENUS] =
   [const { OnceLock::new() }; TARGET_MENUS];
static TARGET_ROWS_SLOT: [OnceLock<usize>; TARGET_MENUS] =
   [const { OnceLock::new() }; TARGET_MENUS];
static TARGET_ID_ARG: [OnceLock<usize>; TARGET_MENUS] = [const { OnceLock::new() }; TARGET_MENUS];
static ROWS_ITEMS: [OnceLock<ItemMenu>; TARGET_MENUS] = [const { OnceLock::new() }; TARGET_MENUS];
static QUALITY_ROWS: OnceLock<(QualityRowsFn, usize)> = OnceLock::new();
static WATCHED_ROWS: OnceLock<WatchedRowsFn> = OnceLock::new();
static START_MENU: OnceLock<StartMenuFn> = OnceLock::new();
static BOX_ROWS: OnceLock<BoxRowsFn> = OnceLock::new();
static SELECT_ORIG: [OnceLock<(ItemSelectFn, u64)>; ITEM_MENUS] =
   [const { OnceLock::new() }; ITEM_MENUS];
static FOLDER_ROWS: OnceLock<(FolderRowsFn, FolderMenu)> = OnceLock::new();
static FOLDER_OPEN: OnceLock<(FolderOpenFn, FolderMenu)> = OnceLock::new();
const ITEM_MENUS: usize = 2;
const SERVER_ITEMS: usize = 0;
const FOLDER_ITEMS: usize = 1;
const ITEM_ID: &str = "sb-";
const SUBMENU_ID: &str = "sm-";
const PICK_BYTES: usize = 0x18;
const RC_HEAD: usize = 16;
const CHECK_ROW: u8 = 1;
const RADIO_ROW: u8 = 2;

fn mark_of(icon: Option<&str>) -> Option<(u8, bool)> {
   match icon? {
      "velacord:check-on" => Some((CHECK_ROW, true)),
      "velacord:check-off" => Some((CHECK_ROW, false)),
      "velacord:radio-on" => Some((RADIO_ROW, true)),
      "velacord:radio-off" => Some((RADIO_ROW, false)),
      _ => None,
   }
}

thread_local! {
   static BUILDING: std::cell::Cell<Option<(usize, Target)>> = const { std::cell::Cell::new(None) };
   static STARTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn supports(target: MenuTarget) -> bool {
   match target {
      MenuTarget::Message => MENU_SYMS.get().is_some(),
      MenuTarget::User => TARGET_ORIG[0].get().is_some(),
      MenuTarget::Channel => TARGET_ORIG[1].get().is_some(),
      MenuTarget::Guild => TARGET_ORIG[2].get().is_some(),
      MenuTarget::Role => ROLE_OPEN.get().is_some(),
      MenuTarget::StreamQuality => {
         QUALITY_ROWS.get().is_some() || START_MENU.get().is_some()
      },
      MenuTarget::WatchedStream => WATCHED_ROWS.get().is_some(),
      MenuTarget::Camera => TARGET_ORIG[CAMERA_MENU].get().is_some(),
      MenuTarget::Folder => FOLDER_ROWS.get().is_some(),
   }
}

pub fn supports_target_menus() -> bool {
   TARGET_ORIG[..CAMERA_MENU].iter().any(|slot| slot.get().is_some())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
   Message { id: u64, channel: u64 },
   User(u64),
   Channel(u64),
   Guild(u64),
   Role(u64),
   Place(MenuTarget),
}

impl Target {
   const fn kind(self) -> MenuTarget {
      match self {
         Self::Message { .. } => MenuTarget::Message,
         Self::User(_) => MenuTarget::User,
         Self::Channel(_) => MenuTarget::Channel,
         Self::Guild(_) => MenuTarget::Guild,
         Self::Role(_) => MenuTarget::Role,
         Self::Place(place) => place,
      }
   }

   const fn id(self) -> u64 {
      match self {
         Self::Message { id, .. }
         | Self::User(id)
         | Self::Channel(id)
         | Self::Guild(id)
         | Self::Role(id) => id,
         Self::Place(place) => slot(place) as u64,
      }
   }
}

const KINDS: usize = 9;

const fn slot(kind: MenuTarget) -> usize {
   match kind {
      MenuTarget::Message => 0,
      MenuTarget::User => 1,
      MenuTarget::Channel => 2,
      MenuTarget::Guild => 3,
      MenuTarget::Role => 4,
      MenuTarget::StreamQuality => 5,
      MenuTarget::WatchedStream => 6,
      MenuTarget::Camera => 7,
      MenuTarget::Folder => 8,
   }
}

#[derive(Clone, Debug)]
pub struct ActionMeta {
   pub id:          u64,
   pub label:       String,
   pub icon:        Option<String>,
   pub danger:      bool,
   pub priority:    i32,
   pub has_visible: bool,
   pub parent:      Option<u64>,
   pub owner:       Owner,
   pub kind:        MenuTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
   Js,
   Wasm { action: u64, child: Option<u32> },
   Tab(u64),
}

static ACTIVE_COUNT: [AtomicUsize; KINDS] = [const { AtomicUsize::new(0) }; KINDS];

fn active(kind: MenuTarget) -> usize {
   ACTIVE_COUNT[slot(kind)].load(Ordering::Acquire)
}
static ACTIONS: LazyLock<RwLock<Vec<ActionMeta>>> = LazyLock::new(|| RwLock::new(Vec::new()));
static JS_ACTIONS: RwLock<Vec<ActionMeta>> = RwLock::new(Vec::new());
static WASM_ACTIONS: RwLock<Vec<ActionMeta>> = RwLock::new(Vec::new());

#[derive(Clone, Copy, PartialEq, Eq)]
struct PendingClick {
   action: u64,
   target: Target,
   owner:  Option<Owner>,
}

const MAX_PENDING_CLICKS: usize = 512;

struct ClickTable<T = PendingClick> {
   order: VecDeque<u64>,
   map:   HashMap<u64, T>,
}

impl<T> ClickTable<T> {
   fn insert(&mut self, value: T) -> u64 {
      let token = NEXT_CLICK_TOKEN.fetch_add(1, Ordering::Relaxed);
      while self.order.len() >= MAX_PENDING_CLICKS {
         if let Some(old) = self.order.pop_front() {
            self.map.remove(&old);
         }
      }
      self.order.push_back(token);
      self.map.insert(token, value);
      token
   }
}

impl<T: PartialEq> ClickTable<T> {
   fn keep(&mut self, value: T) -> u64 {
      let known = self
         .order
         .iter()
         .rposition(|token| self.map.get(token) == Some(&value));
      match known.and_then(|at| self.order.remove(at)) {
         Some(token) => {
            self.order.push_back(token);
            token
         },
         None => self.insert(value),
      }
   }
}

static NEXT_CLICK_TOKEN: AtomicU64 = AtomicU64::new(1);
static CLICKS: LazyLock<Mutex<ClickTable>> = LazyLock::new(|| {
   Mutex::new(ClickTable {
      order: VecDeque::new(),
      map:   HashMap::new(),
   })
});
static WORKER_TX: OnceLock<mpsc::Sender<PendingClick>> = OnceLock::new();

#[derive(Clone, Copy)]
struct PendingSubmenu {
   parent: u64,
   target: Target,
}

static SUBMENUS: LazyLock<Mutex<ClickTable<PendingSubmenu>>> = LazyLock::new(|| {
   Mutex::new(ClickTable {
      order: VecDeque::new(),
      map:   HashMap::new(),
   })
});

static SUBMENU_VTBL: OnceLock<RcFnVtbl> = OnceLock::new();

static MENU_ACTION_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: ptr::null(),
   size:          size_of::<u64>(),
   align:         align_of::<u64>(),
   call_once:     menu_action_callback as *const c_void,
   call_mut:      menu_action_callback as *const c_void,
   call:          menu_action_callback as *const c_void,
   extra:         ptr::null(),
};

pub fn sync_actions(items: Vec<ActionMeta>) {
   if let Ok(mut guard) = JS_ACTIONS.write() {
      *guard = items;
   }
   merge();
}

pub fn wasm_added(action: &WasmAction) {
   static NEXT: AtomicU64 = AtomicU64::new(1 << 48);
   let meta = |choice: &ChoiceSpec, parent: Option<u64>, child| {
      ActionMeta {
         id: NEXT.fetch_add(1, Ordering::Relaxed),
         label: choice.label.clone(),
         icon: icon_of(choice.icon.as_ref()),
         danger: choice.danger,
         priority: action.priority,
         has_visible: action.conditional && parent.is_none(),
         parent,
         owner: Owner::Wasm {
            action: action.id,
            child,
         },
         kind: action.target,
      }
   };
   let row = meta(&action.row, None, None);
   let parent = row.id;
   let rows = std::iter::once(row).chain(
      action
         .children
         .iter()
         .zip(0..)
         .map(|(child, index)| meta(child, Some(parent), Some(index))),
   );
   if let Ok(mut guard) = WASM_ACTIONS.write() {
      guard.extend(rows);
   }
   merge();
}

fn icon_of(icon: Option<&IconSpec>) -> Option<String> {
   match icon? {
      IconSpec::Mana(name) => Some(name.clone()),
      IconSpec::Svg(_) | IconSpec::Url(_) => None,
   }
}

pub fn tab_added(tab: &WasmTab) {
   static NEXT: AtomicU64 = AtomicU64::new(1 << 56);
   let row = ActionMeta {
      id:          NEXT.fetch_add(1, Ordering::Relaxed),
      label:       tab.title.clone(),
      icon:        icon_of(tab.icon.as_ref()),
      danger:      false,
      priority:    tab.priority,
      has_visible: false,
      parent:      None,
      owner:       Owner::Tab(tab.id),
      kind:        MenuTarget::Message,
   };
   if let Ok(mut guard) = WASM_ACTIONS.write() {
      guard.push(row);
   }
   merge();
}

pub fn tab_removed(tab: u64) {
   if let Ok(mut guard) = WASM_ACTIONS.write() {
      guard.retain(|meta| !matches!(meta.owner, Owner::Tab(id) if id == tab));
   }
   merge();
}

fn author_of(json: &str) -> Option<u64> {
   #[derive(serde::Deserialize)]
   struct Author {
      id: String,
   }

   #[derive(serde::Deserialize)]
   struct Message {
      author: Option<Author>,
   }

   serde_json::from_str::<Message>(json).ok()?.author?.id.parse().ok()
}

pub fn wasm_removed(action: u64) {
   if let Ok(mut guard) = WASM_ACTIONS.write() {
      guard.retain(|meta| !matches!(meta.owner, Owner::Wasm { action: id, .. } if id == action));
   }
   merge();
}

fn merge() {
   let mut items = [&JS_ACTIONS, &WASM_ACTIONS]
      .iter()
      .filter_map(|list| list.read().ok().map(|list| list.clone()))
      .flatten()
      .collect::<Vec<_>>();
   items.sort_by_key(|item| (item.priority, item.id));
   let mut counts = [0_usize; KINDS];
   for item in &items {
      counts[slot(item.kind)] += 1;
   }
   let len = items.len();
   if let Ok(mut guard) = ACTIONS.write() {
      *guard = items;
   }
   for (count, held) in counts.into_iter().zip(&ACTIVE_COUNT) {
      held.store(count, Ordering::Release);
   }
   ASKED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clear();
   thaw(None);
   LABELS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clear();
   if len > 0 {
      ensure_worker();
   }
}

fn ensure_worker() -> &'static mpsc::Sender<PendingClick> {
   WORKER_TX.get_or_init(|| {
      let (tx, rx) = mpsc::channel::<PendingClick>();
      let _ = std::thread::Builder::new()
         .name("velacord-msg-act".to_owned())
         .spawn(move || {
            while let Ok(click) = rx.recv() {
               let owner = click.owner.or_else(|| {
                  ACTIONS.read().ok().and_then(|actions| {
                     Some(actions.iter().find(|meta| meta.id == click.action)?.owner)
                  })
               });
               let message = match click.target {
                  Target::Message { id, channel } => Some((id, channel)),
                  Target::User(_)
                  | Target::Channel(_)
                  | Target::Guild(_)
                  | Target::Role(_)
                  | Target::Place(_) => None,
               };
               match (owner, message) {
                  (Some(Owner::Wasm { action, child }), Some((id, channel))) => {
                     phoenix_runtime::wasm_action_press(
                        action,
                        child,
                        &message_json(id, channel),
                     );
                  },
                  (Some(Owner::Wasm { action, child }), None) => {
                     phoenix_runtime::wasm_menu_press(
                        action,
                        child,
                        click.target.kind(),
                        click.target.id(),
                     );
                  },
                  (Some(Owner::Tab(tab)), Some((id, channel))) => {
                     match author_of(&message_json(id, channel)) {
                        Some(user) => phoenix_runtime::wasm_tab_opened(tab, user),
                        None => phoenix_ui_desktop::toast("This message has no author to show"),
                     }
                  },
                  (Some(Owner::Js), Some((id, channel))) => {
                     if let Some(engine) = phoenix_runtime::engine() {
                        crate::js::ui::invoke_message_action(&engine, click.action, id, channel);
                     }
                  },
                  (Some(Owner::Js), None) => {
                     if let Some(engine) = phoenix_runtime::engine() {
                        crate::js::ui::invoke_menu_action(
                           &engine,
                           click.action,
                           click.target.kind(),
                           click.target.id(),
                        );
                     }
                  },
                  (Some(Owner::Tab(_)), None) | (None, _) => {},
               }
               let on = click.target.id();
               LABELS
                  .lock()
                  .unwrap_or_else(PoisonError::into_inner)
                  .invalidate_target(on);
               ASKED
                  .lock()
                  .unwrap_or_else(PoisonError::into_inner)
                  .invalidate_target(on);
               thaw(Some(on));
            }
         });
      tx
   })
}

fn register_click(click: PendingClick) -> u64 {
   CLICKS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(click)
}

unsafe extern "C" fn menu_action_callback(
   data: *const u64,
   _event: *const c_void,
   _window: *mut c_void,
   _app: *mut c_void,
) {
   if data.is_null() {
      return;
   }
   let token = unsafe { ptr::read_unaligned(data) };
   let click = CLICKS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .map
      .get(&token)
      .copied();
   if let Some(click) = click {
      let _ = ensure_worker().send(click);
   }
}

fn message_json(message_id: u64, channel_id: u64) -> String {
   menu_message(message_id)
      .or_else(|| crate::rows::json(message_id).map(|json| json.to_string()))
      .unwrap_or_else(|| {
         #[derive(serde::Serialize)]
         struct Ids {
            id:         String,
            channel_id: String,
         }
         serde_json::to_string(&Ids {
            id:         message_id.to_string(),
            channel_id: channel_id.to_string(),
         })
         .unwrap_or_default()
      })
}

static ICON_NAMES: OnceLock<Vec<String>> = OnceLock::new();

pub fn mana_name(icon: &str) -> Option<&'static str> {
   let id = map_icon(Some(icon))?;
   ICON_NAMES.get()?.get(usize::from(id)).map(String::as_str)
}

pub fn map_icon(icon: Option<&str>) -> Option<u16> {
   let Some(names) = ICON_NAMES.get() else {
      return legacy_icon(icon?);
   };
   let id = |name: &str| {
      names
         .binary_search_by(|probe| probe.as_str().cmp(name))
         .ok()
         .and_then(|at| u16::try_from(at).ok())
   };
   let Some(icon) = icon else {
      return id("PuzzlePiecePlus");
   };
   let snake = icon.rsplit('/').next().unwrap_or(icon);
   let snake = snake.strip_prefix("ic_mana_").unwrap_or(snake);
   let camel: String = snake
      .split('_')
      .map(|word| {
         let mut chars = word.chars();
         chars.next().map_or_else(String::new, |first| {
            first.to_ascii_uppercase().to_string() + chars.as_str()
         })
      })
      .collect();
   id(&camel)
      .or_else(|| id(alias(snake)?))
      .or_else(|| id("PuzzlePiecePlus"))
}

fn alias(icon: &str) -> Option<&'static str> {
   if icon.contains("delete") || icon.contains("trash") {
      Some("Trash")
   } else if icon.contains("copy_id") {
      Some("Id")
   } else if icon.contains("link") {
      Some("Link")
   } else if icon.contains("copy") || icon.contains("code") {
      Some("Copy")
   } else {
      None
   }
}

fn legacy_icon(icon: &str) -> Option<u16> {
   if icon.contains("delete") || icon.contains("trash") {
      Some(0x280)
   } else if icon.contains("copy_id") || icon.contains("id") {
      Some(0x15B)
   } else if icon.contains("link") {
      Some(0x177)
   } else if icon.contains("copy") || icon.contains("angle_brackets") || icon.contains("code") {
      Some(0x099)
   } else {
      None
   }
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   match crate::located::get("menu::icon_names", || icon_names(image)) {
      Ok(names) => {
         let _ = ICON_NAMES.set(names);
      },
      Err(err) => log::warn!("desktop context menu: {err}, menu icons from the built-in list"),
   }
   if !crate::X86_CODE {
      #[cfg(arm64_desktop)]
      arm64::install(image, ix);
      return;
   }
   let menu = match crate::located::MESSAGE_CONTEXT_MENU.get(ix) {
      Ok(menu) => menu,
      Err(err) => {
         log::warn!("desktop context menu: {err}, skipping");
         return;
      },
   };

   let Some(orig_build) = (unsafe {
      crate::hook::<BuildMenuFn>(
         image,
         menu.build_fn,
         build_context_menu_detour as *const () as usize,
         "desktop context menu: hook failed",
      )
   }) else {
      return;
   };

   let syms = unsafe {
      MenuSymbols {
         orig_build:        Some(orig_build),
         msg_ptr_offset:    menu.message,
         msg_id_offset:     menu.message_id_offset,
         channel_id_offset: menu.message_channel_offset,
         props_new:         std::mem::transmute::<usize, PropsNewFn>(menu.props_new),
         with_id:           std::mem::transmute::<usize, WithIdFn>(menu.with_id),
         with_icon:         std::mem::transmute::<usize, WithIconFn>(menu.with_icon),
         with_color:        menu
            .with_color
            .map(|func| std::mem::transmute::<usize, WithColorFn>(func)),
         vec_push:          std::mem::transmute::<usize, VecPushFn>(menu.vec_push),
         separator_tag:     Some(layout::MENU_ITEM_SEPARATOR_TAG),
         layout:            menu.layout,
         id_offset:         None,
         submenu:           submenu(ix),
      }
   };
   let syms = MenuSymbols {
      id_offset: inline_id_offset(&syms),
      ..syms
   };
   let _ = MENU_SYMS.set(syms);
   log::info!(
      "desktop context menu: hooked MessageContextMenu @ {:#x} (msg +{:#x}, id +{:#x}, ch +{:#x}) \
       {:x?}",
      menu.build_fn,
      menu.message,
      menu.message_id_offset,
      menu.message_channel_offset,
      menu.layout,
   );
   install_target_menus(image, ix);
   install_role_menu(image, ix);
   install_stream_menus(image, ix);
   install_folder_menu(image, ix);
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn build_context_menu_detour(
   sret: *mut RawMenuVec,
   input: *const c_void,
   a2: usize,
   a3: usize,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut RawMenuVec {
   let Some(syms) = MENU_SYMS.get() else {
      return sret;
   };

   let wanted = active(MenuTarget::Message) > 0 || double_click::pending() || hover_watching();
   let (message_id, channel_id) = if wanted && !input.is_null() {
      unsafe {
         let bytes = input.cast::<u8>();
         let mid = bytes.add(syms.msg_id_offset).cast::<u64>().read_unaligned();
         let msg_ptr = bytes
            .add(syms.msg_ptr_offset)
            .cast::<*const u8>()
            .read_unaligned();
         let cid = if msg_ptr.is_null() {
            0
         } else {
            remember_message(msg_ptr, mid);
            msg_ptr
               .add(syms.channel_id_offset)
               .cast::<u64>()
               .read_unaligned()
         };
         (mid, cid)
      }
   } else {
      (0, 0)
   };

   #[cfg(all(windows, x86_desktop))]
   crate::hover_delete::menu_opened(message_id);
   let Some(orig_build) = syms.orig_build else {
      return sret;
   };
   let out = unsafe { orig_build(sret, input, a2, a3, s0, s1, s2, s3) };

   if !sret.is_null()
      && let Some(press) = double_click::take_press(message_id)
      && std::panic::catch_unwind(|| press_item(syms, sret, &press.item, press.window, press.app))
         .unwrap_or(false)
   {
      double_click::pressed(message_id);
      return out;
   }
   if !sret.is_null() && double_click::hidden(message_id) {
      unsafe { (*sret).len = 0 };
      return out;
   }

   if message_id == 0 || sret.is_null() || active(MenuTarget::Message) == 0 {
      return out;
   }

   let _ = std::panic::catch_unwind(|| {
      append_plugin_actions(syms, sret, Target::Message {
         id:      message_id,
         channel: channel_id,
      });
   });
   out
}

#[cfg(all(windows, x86_desktop))]
fn hover_watching() -> bool {
   crate::hover_delete::watching()
}

#[cfg(not(all(windows, x86_desktop)))]
const fn hover_watching() -> bool {
   false
}

fn install_target_menus(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let menus = match crate::located::TARGET_MENUS.get(ix) {
      Ok(menus) => menus,
      Err(err) => {
         log::warn!("desktop context menu: {err}, no rows on people or channels");
         return;
      },
   };
   let menus = [
      ("person", &menus.user),
      ("channel", &menus.channel),
      ("server", &menus.guild),
   ]
   .map(|(what, menu)| {
      menu
         .as_ref()
         .inspect_err(|err| log::warn!("desktop context menu: no rows on the {what} menu: {err}"))
         .ok()
         .map(|menu| (what, *menu))
   });
   let mut unique = menus.iter().flatten().map(|(_, menu)| menu.rows).collect::<Vec<_>>();
   unique.sort_unstable();
   unique.dedup();
   let row_detours = [
      rows_detour::<0> as *const () as usize,
      rows_detour::<1> as *const () as usize,
      rows_detour::<2> as *const () as usize,
   ];
   let mut hooked_rows = Vec::with_capacity(unique.len());
   let items_of = |step: usize| {
      menus
         .iter()
         .flatten()
         .find(|(_, menu)| menu.rows == step)
         .and_then(|(_, menu)| menu.items)
   };
   for (slot, &step) in unique.iter().enumerate() {
      if let Some(items) = items_of(step) {
         if !hook_select::<SERVER_ITEMS>(image, items.select, items.action_tag) {
            continue;
         }
         let _ = ROWS_ITEMS[slot].set(items);
      }
      if let Some(rows) = unsafe {
         crate::hook::<MenuRowsFn>(
            image,
            step,
            row_detours[slot],
            "desktop context menu: menu rows hook failed",
         )
      } {
         let _ = ROWS_ORIG[slot].set(rows);
         hooked_rows.push((step, slot));
      }
   }
   let builder_detours = [
      target_detour::<0> as *const () as usize,
      target_detour::<1> as *const () as usize,
      target_detour::<2> as *const () as usize,
   ];
   for (kind_idx, menu) in menus.into_iter().enumerate() {
      let Some((what, menu)) = menu else {
         continue;
      };
      let Some(&(_, rows_slot)) = hooked_rows.iter().find(|&&(addr, _)| addr == menu.rows) else {
         continue;
      };
      if let Some(build_fn) = unsafe {
         crate::hook::<BuildTargetFn>(
            image,
            menu.build,
            builder_detours[kind_idx],
            &format!("desktop context menu: {what} menu hook failed"),
         )
      } {
         let _ = TARGET_ROWS_SLOT[kind_idx].set(rows_slot);
         let _ = TARGET_ID_ARG[kind_idx].set(menu.id_arg);
         let _ = TARGET_ORIG[kind_idx].set(build_fn);
         log::info!("desktop context menu: hooked the {what} menu @ {:#x}", menu.build);
      }
   }
}

fn install_stream_menus(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let menus = match crate::located::STREAM_MENUS.get(ix) {
      Ok(menus) => menus,
      Err(err) => return log::warn!("desktop context menu: {err}, no rows on streams"),
   };
   match &menus.quality {
      Ok(found) => {
         if let Some(original) = unsafe {
            crate::hook_sret::<QualityRowsFn>(
               image,
               found.rows,
               quality_rows as *const () as usize,
               "desktop context menu: stream quality hook failed",
            )
         } {
            let _ = QUALITY_ROWS.set((original, found.checked));
            crate::stream::found_pick(found.pick);
            log::info!("desktop context menu: hooked the stream quality menu @ {:#x}", found.rows);
         }
      },
      Err(err) => log::warn!("desktop context menu: no rows on the stream quality menu: {err}"),
   }
   match &menus.watched {
      Ok(at) => {
         if let Some(original) = unsafe {
            crate::hook_sret::<WatchedRowsFn>(
               image,
               *at,
               watched_rows as *const () as usize,
               "desktop context menu: watched stream hook failed",
            )
         } {
            let _ = WATCHED_ROWS.set(original);
            log::info!("desktop context menu: hooked the menu of watched streams @ {at:#x}");
         }
      },
      Err(err) => log::warn!("desktop context menu: no rows on watched streams: {err}"),
   }
   match &menus.start {
      Ok(menu) => install_start_menu(image, menu),
      Err(err) => log::warn!("desktop context menu: no rows before a stream starts: {err}"),
   }
   match &menus.camera {
      Ok(menu) => install_camera_menu(image, menu),
      Err(err) => log::warn!("desktop context menu: no rows on the camera menu: {err}"),
   }
}

fn install_start_menu(image: &Image<'static>, menu: &StartMenu) {
   let Some(rows) = (unsafe {
      crate::hook::<BoxRowsFn>(
         image,
         menu.boxed,
         box_rows as *const () as usize,
         "desktop context menu: stream options rows hook failed",
      )
   }) else {
      return;
   };
   let _ = BOX_ROWS.set(rows);
   if let Some(build) = unsafe {
      crate::hook_sret::<StartMenuFn>(
         image,
         menu.build,
         start_menu as *const () as usize,
         "desktop context menu: stream options hook failed",
      )
   } {
      let _ = START_MENU.set(build);
      log::info!("desktop context menu: hooked the stream options @ {:#x}", menu.build);
   }
}

unsafe extern "C" fn start_menu(out: *mut c_void, app: *mut c_void) -> *mut c_void {
   let build = START_MENU.wait();
   let held = STARTING.replace(active(MenuTarget::StreamQuality) > 0);
   let made = unsafe { build(out, app) };
   STARTING.set(held);
   made
}

unsafe extern "C" fn box_rows(rows: *mut RawMenuVec) -> *mut c_void {
   let original = BOX_ROWS.wait();
   if !rows.is_null()
      && STARTING.replace(false)
      && let Some(syms) = MENU_SYMS.get()
   {
      let _ = std::panic::catch_unwind(|| {
         append_plugin_actions(syms, rows, Target::Place(MenuTarget::StreamQuality));
      });
   }
   unsafe { original(rows) }
}

fn install_camera_menu(image: &Image<'static>, menu: &TargetMenu) {
   let Some(rows) = (unsafe {
      crate::hook::<MenuRowsFn>(
         image,
         menu.rows,
         rows_detour::<CAMERA_MENU> as *const () as usize,
         "desktop context menu: camera menu rows hook failed",
      )
   }) else {
      return;
   };
   let _ = ROWS_ORIG[CAMERA_MENU].set(rows);
   if let Some(build) = unsafe {
      crate::hook::<BuildTargetFn>(
         image,
         menu.build,
         target_detour::<CAMERA_MENU> as *const () as usize,
         "desktop context menu: camera menu hook failed",
      )
   } {
      let _ = TARGET_ROWS_SLOT[CAMERA_MENU].set(CAMERA_MENU);
      let _ = TARGET_ORIG[CAMERA_MENU].set(build);
      log::info!("desktop context menu: hooked the camera menu @ {:#x}", menu.build);
   }
}

unsafe extern "C" fn quality_rows(out: *mut RawMenuVec, app: *mut c_void) -> *mut RawMenuVec {
   let &(original, checked) = QUALITY_ROWS.wait();
   let made = unsafe { original(out, app) };
   if let Some(syms) = MENU_SYMS.get()
      && !out.is_null()
   {
      let _ = std::panic::catch_unwind(|| {
         if let Some((kind, value)) = unsafe { picked_quality(syms, out, checked) } {
            crate::stream::showed(kind, value);
         }
         append_plugin_actions(syms, out, Target::Place(MenuTarget::StreamQuality));
      });
   }
   made
}

unsafe extern "C" fn watched_rows(
   out: *mut RawMenuVec,
   a1: usize,
   a2: usize,
   a3: usize,
) -> *mut RawMenuVec {
   let original = WATCHED_ROWS.wait();
   let made = unsafe { original(out, a1, a2, a3) };
   if let Some(syms) = MENU_SYMS.get()
      && !out.is_null()
      && unsafe { (*out).len } > 0
   {
      let _ = std::panic::catch_unwind(|| {
         append_plugin_actions(syms, out, Target::Place(MenuTarget::WatchedStream));
      });
   }
   made
}

unsafe fn picked_quality(
   syms: &MenuSymbols,
   vec: *const RawMenuVec,
   checked: usize,
) -> Option<(u32, u32)> {
   let at = &syms.layout;
   let vec = unsafe { &*vec };
   if vec.len == 0 || vec.ptr.is_null() || at.props + checked >= at.size {
      return None;
   }
   let items = unsafe { std::slice::from_raw_parts(vec.ptr.cast::<u8>(), vec.len * at.size) };
   items.chunks_exact(at.size).find_map(|item| {
      let word = |offset: usize| {
         item
            .get(offset..offset + 8)
            .and_then(|bytes| bytes.try_into().ok())
            .map_or(0, usize::from_le_bytes)
      };
      if word(0) as u64 != at.action_tag || item[at.props + checked] != 1 {
         return None;
      }
      let (rc, vtbl) = (word(at.on_click) as *const u8, word(at.on_click + 8) as *const RcFnVtbl);
      if rc.is_null() || vtbl.is_null() || unsafe { (*vtbl).size } != PICK_BYTES {
         return None;
      }
      let [kind, value] = unsafe { rc.add(RC_HEAD).cast::<[u32; 2]>().read_unaligned() };
      crate::stream::can_pick(kind).then_some((kind, value))
   })
}

fn install_folder_menu(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let menu = match crate::located::FOLDER_MENU.get(ix) {
      Ok(menu) => menu,
      Err(err) => return log::warn!("desktop context menu: {err}, no rows on folders"),
   };
   if !hook_select::<FOLDER_ITEMS>(image, menu.select, menu.action_tag) {
      return;
   }
   let Some(open) = (unsafe {
      crate::hook_sret::<FolderOpenFn>(
         image,
         menu.open,
         folder_open as *const () as usize,
         "desktop context menu: folder submenu hook failed",
      )
   }) else {
      return;
   };
   let _ = FOLDER_OPEN.set((open, menu));
   if let Some(rows) = unsafe {
      crate::hook_sret::<FolderRowsFn>(
         image,
         menu.build,
         folder_rows as *const () as usize,
         "desktop context menu: folder menu hook failed",
      )
   } {
      log::info!("desktop context menu: hooked the folder menu @ {:#x}", menu.build);
      let _ = FOLDER_ROWS.set((rows, menu));
   }
}

unsafe extern "C" fn folder_rows(
   out: *mut RawMenuVec,
   a1: usize,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
) -> *mut RawMenuVec {
   let (original, menu) = FOLDER_ROWS.wait();
   let made = unsafe { original(out, a1, a2, a3, a4, a5) };
   if !out.is_null() && active(MenuTarget::Folder) > 0 {
      let _ = std::panic::catch_unwind(|| append_folder_rows(menu, out));
   }
   made
}

unsafe extern "C" fn folder_open(
   out: *mut RawMenuVec,
   a1: usize,
   a2: usize,
   id: *const u8,
   len: usize,
) -> *mut RawMenuVec {
   let (original, menu) = FOLDER_OPEN.wait();
   let pending = (!out.is_null() && !id.is_null() && len < size_of::<Text>())
      .then(|| unsafe { std::slice::from_raw_parts(id, len) })
      .and_then(|id| std::str::from_utf8(id).ok()?.strip_prefix(SUBMENU_ID)?.parse().ok())
      .map(|parent| {
         PendingSubmenu {
            parent,
            target: Target::Place(MenuTarget::Folder),
         }
      });
   let Some(pending) = pending else {
      return unsafe { original(out, a1, a2, id, len) };
   };
   unsafe { out.write(RawMenuVec::empty()) };
   let _ = std::panic::catch_unwind(|| {
      let rows = ItemRows::new(&menu.items);
      for child in submenu_actions(pending) {
         rows.push_action(out, &child, pending.target, Some(menu.mark));
      }
   });
   out
}

fn append_folder_rows(menu: &FolderMenu, vec: *mut RawMenuVec) {
   let target = Target::Place(MenuTarget::Folder);
   let (actions, visible) = menu_actions(target);
   if visible.is_empty() {
      return;
   }
   let rows = ItemRows::new(&menu.items);
   if let Some(tag) = menu.separator
      && unsafe { (*vec).len } > 0
   {
      let mut line = RawMenuItem::zeroed();
      line.put(0, tag);
      unsafe { (rows.push)(vec, &raw mut line) };
   }
   for action in &visible {
      if actions.iter().any(|child| child.parent == Some(action.id)) {
         let mut row = rows.row(&format!("{SUBMENU_ID}{}", action.id), &action.label);
         row.put(menu.submenu, 1u8);
         unsafe { (rows.push)(vec, &raw mut row) };
      } else {
         rows.push_action(vec, action, target, Some(menu.mark));
      }
   }
}

struct ItemRows {
   push: ItemPushFn,
   new:  ItemNewFn,
   text: TextFn,
}

impl ItemRows {
   fn new(layout: &ItemMenu) -> Self {
      unsafe {
         Self {
            push: std::mem::transmute::<usize, ItemPushFn>(layout.push),
            new:  std::mem::transmute::<usize, ItemNewFn>(layout.new),
            text: std::mem::transmute::<usize, TextFn>(layout.text),
         }
      }
   }

   fn row(&self, id: &str, name: &str) -> RawMenuItem {
      let mut label: Text = [0; 3];
      let mut item = RawMenuItem::zeroed();
      unsafe {
         (self.text)(&raw mut label, name.as_ptr(), name.len());
         (self.new)(&raw mut item, id.as_ptr(), id.len(), &raw const label);
      }
      item
   }

   fn push_action(
      &self,
      vec: *mut RawMenuVec,
      action: &ActionMeta,
      target: Target,
      mark_at: Option<usize>,
   ) {
      let token = CLICKS
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .keep(PendingClick {
            action: action.id,
            target,
            owner: is_dynamic_row(action.id).then_some(action.owner),
         });
      let mut item = self.row(&format!("{ITEM_ID}{token}"), &action.label);
      if let (Some(at), Some((row, on))) = (mark_at, mark_of(action.icon.as_deref())) {
         item.put(at, row);
         item.put(at + 1, u8::from(on));
      }
      unsafe { (self.push)(vec, &raw mut item) };
   }
}

fn hook_select<const MENU: usize>(image: &Image<'static>, at: usize, action_tag: u64) -> bool {
   if SELECT_ORIG[MENU].get().is_some() {
      return true;
   }
   let Some(select) = (unsafe {
      crate::hook::<ItemSelectFn>(
         image,
         at,
         select_detour::<MENU> as *const () as usize,
         "desktop context menu: menu click hook failed",
      )
   }) else {
      return false;
   };
   SELECT_ORIG[MENU].set((select, action_tag)).is_ok()
}

unsafe extern "C" fn target_detour<const KIND: usize>(
   sret: *mut c_void,
   a1: u64,
   a2: usize,
   a3: usize,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut c_void {
   let (Some(&build), Some(&rows_slot)) = (TARGET_ORIG[KIND].get(), TARGET_ROWS_SLOT[KIND].get())
   else {
      return sret;
   };
   let id = match TARGET_ID_ARG[KIND].get() {
      Some(1) => a2 as u64,
      Some(2) => a3 as u64,
      _ => a1,
   };
   let target = match KIND {
      0 => Target::User(id),
      1 => Target::Channel(id),
      CAMERA_MENU => Target::Place(MenuTarget::Camera),
      _ => Target::Guild(id),
   };
   let held = BUILDING.replace((active(target.kind()) > 0).then_some((rows_slot, target)));
   let out = unsafe { build(sret, a1, a2, a3, s0, s1, s2, s3) };
   BUILDING.set(held);
   out
}

unsafe extern "C" fn rows_detour<const SLOT: usize>(
   sret: *mut c_void,
   items: *mut RawMenuVec,
   a2: usize,
   a3: usize,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut c_void {
   let Some(&rows) = ROWS_ORIG[SLOT].get() else {
      return sret;
   };
   if !items.is_null()
      && let Some((expected, target)) = BUILDING.get()
      && expected == SLOT
   {
      BUILDING.set(None);
      if let Some(layout) = ROWS_ITEMS[SLOT].get() {
         let _ = std::panic::catch_unwind(|| {
            append_item_rows(layout, items, target);
         });
      } else if let Some(menu) = MENU_SYMS.get() {
         let _ = std::panic::catch_unwind(|| {
            append_plugin_actions(menu, items, target);
         });
      }
   }
   unsafe { rows(sret, items, a2, a3, s0, s1, s2, s3) }
}

static MENU_MESSAGE: Mutex<Option<(u64, std::time::Instant, String)>> = Mutex::new(None);
const MENU_MESSAGE_FRESH: std::time::Duration = std::time::Duration::from_millis(500);

unsafe fn remember_message(message: *const u8, id: u64) {
   if MENU_MESSAGE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .is_some_and(|(held, at, _)| *held == id && at.elapsed() < MENU_MESSAGE_FRESH)
   {
      return;
   }
   if let Some(json) = unsafe { crate::message::json(message, id) } {
      *MENU_MESSAGE.lock().unwrap_or_else(PoisonError::into_inner) =
         Some((id, std::time::Instant::now(), json));
   }
}

pub fn menu_message(id: u64) -> Option<String> {
   MENU_MESSAGE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .filter(|(held, ..)| *held == id)
      .map(|(.., json)| json.clone())
}

const ASKED_FRESH: std::time::Duration = std::time::Duration::from_millis(500);

const ASKED_MAX: usize = 256;

struct MenuCache<V> {
   epoch: u64,
   map:   HashMap<(u64, u64), (V, std::time::Instant)>,
}

impl<V> MenuCache<V> {
   fn new() -> Self {
      Self {
         epoch: 0,
         map:   HashMap::new(),
      }
   }

   fn clear(&mut self) {
      self.epoch = self.epoch.wrapping_add(1);
      self.map.clear();
   }

   fn invalidate_target(&mut self, target_id: u64) {
      self.epoch = self.epoch.wrapping_add(1);
      self.map.retain(|key, _| key.1 != target_id);
   }

   fn fresh(&self, key: &(u64, u64), now: std::time::Instant) -> Option<&V> {
      self
         .map
         .get(key)
         .filter(|(_, at)| now.duration_since(*at) < ASKED_FRESH)
         .map(|(val, _)| val)
   }

   fn insert_if_current(
      &mut self,
      epoch: u64,
      key: (u64, u64),
      value: V,
      now: std::time::Instant,
   ) {
      if self.epoch != epoch {
         return;
      }
      if self.map.len() >= ASKED_MAX {
         self
            .map
            .retain(|_, (_, at)| now.duration_since(*at) < ASKED_FRESH);
         if self.map.len() >= ASKED_MAX
            && let Some(oldest) = self
               .map
               .iter()
               .min_by_key(|(_, (_, at))| *at)
               .map(|(key, _)| *key)
         {
            self.map.remove(&oldest);
         }
      }
      self.map.insert(key, (value, now));
   }
}

static ASKED: LazyLock<Mutex<MenuCache<bool>>> = LazyLock::new(|| Mutex::new(MenuCache::new()));

static FROZEN: LazyLock<Mutex<HashMap<(u64, u64), bool>>> =
   LazyLock::new(|| Mutex::new(HashMap::new()));

static FROZEN_ROWS: LazyLock<Mutex<HashMap<(u64, u64), Vec<ChoiceSpec>>>> =
   LazyLock::new(|| Mutex::new(HashMap::new()));

const MENU_CLOSED: std::time::Duration = std::time::Duration::from_millis(700);

struct OpenMenu {
   target:  u64,
   built:   std::time::Instant,
   changed: bool,
}

static OPEN_MENU: Mutex<Option<OpenMenu>> = Mutex::new(None);

fn same_menu(open: Option<&OpenMenu>, target_id: u64, now: std::time::Instant) -> bool {
   open.is_some_and(|open| {
      open.target == target_id && !(open.changed && now.duration_since(open.built) > MENU_CLOSED)
   })
}

fn menu_built(target_id: u64) {
   let now = std::time::Instant::now();
   let mut open = OPEN_MENU.lock().unwrap_or_else(PoisonError::into_inner);
   let same = same_menu(open.as_ref(), target_id, now);
   if !same {
      thaw(None);
      #[cfg(x86_desktop)]
      crate::dm_list::menu_opened();
   }
   *open = Some(OpenMenu {
      target:  target_id,
      built:   now,
      changed: same && open.as_ref().is_some_and(|open| open.changed),
   });
}

pub fn message_changed(message: u64) {
   if let Some(open) = OPEN_MENU.lock().unwrap_or_else(PoisonError::into_inner).as_mut()
      && open.target == message
   {
      open.changed = true;
   }
}

#[cfg(x86_desktop)]
pub fn new_menu() {
   *OPEN_MENU.lock().unwrap_or_else(PoisonError::into_inner) = None;
   thaw(None);
}

pub fn thaw(target_id: Option<u64>) {
   let mut held = FROZEN.lock().unwrap_or_else(PoisonError::into_inner);
   let mut rows = FROZEN_ROWS.lock().unwrap_or_else(PoisonError::into_inner);
   match target_id {
      Some(id) => {
         held.retain(|key, _| key.1 != id);
         rows.retain(|key, _| key.1 != id);
      },
      None => {
         held.clear();
         rows.clear();
      },
   }
}

fn shown(action: u64, target: Target, ask: impl FnOnce() -> Option<bool>) -> bool {
   let key = (action, target.id());
   if let Some(&answer) = FROZEN.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
      return answer;
   }
   let answer = asked(key, std::time::Instant::now(), ask);
   FROZEN
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(key, answer);
   answer
}

fn asked(key: (u64, u64), now: std::time::Instant, ask: impl FnOnce() -> Option<bool>) -> bool {
   let epoch = {
      let held = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
      if let Some(&answer) = held.fresh(&key, now) {
         return answer;
      }
      held.epoch
   };
   let fresh = ask();
   let mut held = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
   let Some(answer) = fresh else {
      return held.map.get(&key).is_some_and(|(answer, _)| *answer);
   };
   held.insert_if_current(epoch, key, answer, now);
   answer
}

fn menu_actions(target: Target) -> (Vec<ActionMeta>, Vec<ActionMeta>) {
   menu_built(target.id());
   let kind = target.kind();
   let actions: Vec<ActionMeta> = ACTIONS.read().map_or_else(
      |_| Vec::new(),
      |guard| {
         guard
            .iter()
            .filter(|action| action.kind == kind)
            .cloned()
            .collect()
      },
   );
   if actions.is_empty() {
      return (actions, Vec::new());
   }

   let visible = actions
      .iter()
      .filter(|action| action.parent.is_none())
      .filter(|action| {
         if !action.has_visible {
            return true;
         }
         match (action.owner, target) {
            (Owner::Wasm { action: id, .. }, Target::Message { id: message, channel }) => {
               shown(action.id, target, || {
                  phoenix_runtime::wasm_action_asked(id, &message_json(message, channel))
               })
            },
            (Owner::Wasm { action: id, .. }, _) => {
               shown(action.id, target, || {
                  phoenix_runtime::wasm_menu_asked(id, kind, target.id())
               })
            },
            (Owner::Tab(_), _) => true,
            (Owner::Js, Target::Message { id, channel }) => shown(action.id, target, || {
               phoenix_runtime::try_engine().map(|engine| {
                  crate::js::ui::check_action_visible(&engine, action.id, id, channel)
               })
            }),
            (Owner::Js, _) => shown(action.id, target, || {
               phoenix_runtime::try_engine().map(|engine| {
                  crate::js::ui::check_menu_visible(&engine, action.id, kind, target.id())
               })
            }),
         }
      })
      .cloned()
      .collect();
   (actions, visible)
}

fn append_plugin_actions(syms: &MenuSymbols, vec: *mut RawMenuVec, target: Target) {
   let (actions, visible) = menu_actions(target);
   if visible.is_empty() {
      return;
   }

   let has_existing = unsafe { (*vec).len > 0 };
   if has_existing && let Some(tag) = syms.separator_tag {
      let mut sep = RawMenuItem::zeroed();
      sep.put(0, tag);
      unsafe { (syms.vec_push)(vec, &raw mut sep) };
   }

   for action in &visible {
      let mut children = actions
         .iter()
         .filter(|child| child.parent == Some(action.id))
         .peekable();
      if children.peek().is_none() {
         if let Some(mut item) = action_item(syms, action, target) {
            unsafe { (syms.vec_push)(vec, &raw mut item) };
         }
      } else if let Some(mut item) = syms
         .submenu
         .and_then(|submenu| submenu_item(syms, &submenu, action, target))
      {
         unsafe { (syms.vec_push)(vec, &raw mut item) };
      } else {
         let mut inline: Vec<ActionMeta> = children.cloned().collect();
         relabel(&mut inline, PendingSubmenu {
            parent: action.id,
            target,
         });
         for child in &inline {
            if let Some(mut item) = action_item(syms, child, target) {
               unsafe { (syms.vec_push)(vec, &raw mut item) };
            }
         }
      }
   }
}

fn append_item_rows(layout: &ItemMenu, vec: *mut RawMenuVec, target: Target) {
   let (actions, visible) = menu_actions(target);
   let mut rows = Vec::new();
   for action in &visible {
      let mut children = actions
         .iter()
         .filter(|child| child.parent == Some(action.id))
         .cloned()
         .collect::<Vec<_>>();
      if children.is_empty() {
         rows.push(action.clone());
      } else {
         relabel(&mut children, PendingSubmenu {
            parent: action.id,
            target,
         });
         rows.extend(children);
      }
   }
   let made = ItemRows::new(layout);
   for action in &rows {
      made.push_action(vec, action, target, None);
   }
}

unsafe extern "C" fn select_detour<const MENU: usize>(
   out: *mut [usize; 3],
   handler: *const c_void,
   id: *const u8,
   a3: usize,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut [usize; 3] {
   let Some(&(select, tag)) = SELECT_ORIG[MENU].get() else {
      return out;
   };
   let token = unsafe {
      let len = usize::from(*id);
      (len < size_of::<Text>())
         .then(|| std::slice::from_raw_parts(id.add(1), len))
         .and_then(|bytes| std::str::from_utf8(bytes).ok())
         .and_then(|id| id.strip_prefix(ITEM_ID))
         .and_then(|token| token.parse::<u64>().ok())
   };
   let ours = token.filter(|token| {
      CLICKS
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .map
         .contains_key(token)
   });
   if let Some(token) = ours
      && let Some(rc) = gpui::alloc_rc_u64(token)
   {
      unsafe {
         out.write([
            usize::try_from(tag).unwrap_or_default(),
            rc as usize,
            (&raw const MENU_ACTION_VTBL) as usize,
         ]);
      }
      return out;
   }
   unsafe { select(out, handler, id, a3, s0, s1, s2, s3) }
}

fn finish_item(
   syms: &MenuSymbols,
   mut item: RawMenuItem,
   props: usize,
   action: &ActionMeta,
) -> RawMenuItem {
   let label_ss = SharedString::from_str(&action.label);
   let id_str = gpui::intern_str(&format!("velacord-msg-action-{}", action.id));
   let mark = mark_of(action.icon.as_deref());
   unsafe {
      (syms.props_new)(
         item.as_mut_ptr().add(props),
         &raw const label_ss,
         mark.map_or(0, |(row, _)| row),
         mark.map_or(0, |(_, on)| u8::from(on)),
      );

      let mut next = RawMenuItem::zeroed();
      (syms.with_id)(&raw mut next, &raw mut item, id_str.as_ptr(), id_str.len());
      let mut item = next;

      let icon = match (&action.icon, action.parent) {
         (None, Some(_)) => None,
         _ if mark.is_some() => None,
         (icon, _) => map_icon(icon.as_deref()),
      };
      if let Some(icon_id) = icon {
         let mut next = RawMenuItem::zeroed();
         (syms.with_icon)(&raw mut next, &raw mut item, icon_id);
         item = next;
      }

      if action.danger
         && let Some(with_color) = syms.with_color
      {
         let mut next = RawMenuItem::zeroed();
         with_color(&raw mut next, &raw mut item, 2);
         item = next;
      }
      item
   }
}

fn action_item(syms: &MenuSymbols, action: &ActionMeta, target: Target) -> Option<RawMenuItem> {
   let token = register_click(PendingClick {
      action: action.id,
      target,
      owner: is_dynamic_row(action.id).then_some(action.owner),
   });
   let rc_ptr = gpui::alloc_rc_u64(token)
      .or_else(|| (!crate::X86_CODE).then(|| gpui::pinned_rc_u64(token)))?;
   let at = &syms.layout;
   let mut item = RawMenuItem::zeroed();
   item.put(0, at.action_tag);
   item.put(at.on_click_tag, 0u64);
   item.put(at.on_click, rc_ptr);
   item.put(at.on_click + 8, &raw const MENU_ACTION_VTBL);
   Some(finish_item(syms, item, at.props, action))
}

fn submenu(ix: &crate::located::LazyIndex<'_>) -> Option<SubmenuLayout> {
   let layout = crate::located::SUBMENU
      .get(ix)
      .inspect_err(|err| log::warn!("desktop context menu: {err}, submenus show inline"))
      .ok()?;
   let build = build_submenu as *const () as usize;
   let Some(call) = (if crate::X86_CODE {
      Some(build)
   } else {
      phoenix_hook::image::sret_callee(build)
   }) else {
      log::warn!("desktop context menu: no memory for the submenu thunk, submenus show inline");
      return None;
   };
   let call = ptr::with_exposed_provenance::<c_void>(call);
   SUBMENU_VTBL.get_or_init(|| {
      RcFnVtbl {
         drop_in_place: ptr::null(),
         size: size_of::<u64>(),
         align: align_of::<u64>(),
         call_once: call,
         call_mut: call,
         call,
         extra: ptr::null(),
      }
   });
   Some(layout)
}

fn submenu_item(
   syms: &MenuSymbols,
   submenu: &SubmenuLayout,
   action: &ActionMeta,
   target: Target,
) -> Option<RawMenuItem> {
   let vtbl = SUBMENU_VTBL.get()?;
   if submenu.props_size != syms.layout.props_size {
      return None;
   }
   let token = SUBMENUS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(PendingSubmenu {
         parent: action.id,
         target,
      });
   let rc_ptr = gpui::alloc_rc_u64(token)
      .or_else(|| (!crate::X86_CODE).then(|| gpui::pinned_rc_u64(token)))?;
   let mut item = RawMenuItem::zeroed();
   item.put(0, submenu.tag);
   item.put(submenu.builder, rc_ptr);
   item.put(submenu.builder + 8, ptr::from_ref(vtbl));
   item.put(submenu.kind, submenu.kind_value);
   Some(finish_item(syms, item, submenu.props, action))
}

static LABELS: LazyLock<Mutex<MenuCache<Vec<ChoiceSpec>>>> =
   LazyLock::new(|| Mutex::new(MenuCache::new()));

fn relabel(children: &mut [ActionMeta], pending: PendingSubmenu) {
   if let Some(rows) = fetch_rows(children, pending) {
      apply_relabel(children, &rows);
   }
}

fn fetch_rows(children: &[ActionMeta], pending: PendingSubmenu) -> Option<Vec<ChoiceSpec>> {
   let (target, key) = (pending.target, (pending.parent, pending.target.id()));
   if matches!(target, Target::Message { .. }) {
      return None;
   }
   let owner = children.first()?.owner;
   let now = std::time::Instant::now();
   let epoch = {
      let held = LABELS.lock().unwrap_or_else(PoisonError::into_inner);
      if let Some(rows) = held.fresh(&key, now) {
         return Some(rows.clone());
      }
      held.epoch
   };
   let fresh = ask_children(owner, pending.parent, target);
   let mut held = LABELS.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(rows) = fresh {
      held.insert_if_current(epoch, key, rows.clone(), now);
      Some(rows)
   } else {
      held.map.get(&key).map(|(cached, _)| cached.clone())
   }
}

const MOST_SUBMENU_ROWS: usize = 128;
const DYNAMIC_ROW: u64 = 1 << 63;

const fn dynamic_row_id(parent: u64, index: u32) -> u64 {
   DYNAMIC_ROW | (parent << 8) | index as u64
}

const fn is_dynamic_row(id: u64) -> bool {
   id & DYNAMIC_ROW != 0
}

fn is_dynamic(children: &[ActionMeta], rows: &[ChoiceSpec]) -> bool {
   !rows.is_empty()
      && rows.len() != children.len()
      && children
         .first()
         .is_some_and(|child| matches!(child.owner, Owner::Wasm { .. }))
}

fn submenu_rows(children: &[ActionMeta], pending: PendingSubmenu) -> Option<Vec<ChoiceSpec>> {
   let key = (pending.parent, pending.target.id());
   if let Some(rows) = frozen_rows(key) {
      return Some(rows);
   }
   let rows = fetch_rows(children, pending)?;
   if is_dynamic(children, &rows) {
      freeze_rows(key, rows.clone());
   }
   Some(rows)
}

fn frozen_rows(key: (u64, u64)) -> Option<Vec<ChoiceSpec>> {
   FROZEN_ROWS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .get(&key)
      .cloned()
}

fn freeze_rows(key: (u64, u64), rows: Vec<ChoiceSpec>) {
   FROZEN_ROWS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(key, rows);
}

fn mana(icon: Option<&IconSpec>) -> Option<String> {
   match icon {
      Some(IconSpec::Mana(name)) => Some(name.clone()),
      Some(IconSpec::Svg(_) | IconSpec::Url(_)) | None => None,
   }
}

fn fill_submenu(mut children: Vec<ActionMeta>, rows: Option<&[ChoiceSpec]>) -> Vec<ActionMeta> {
   let Some(rows) = rows else {
      return children;
   };
   if !is_dynamic(&children, rows) {
      apply_relabel(&mut children, rows);
      return children;
   }
   let Some(first) = children.first() else {
      return children;
   };
   let (Some(parent), Owner::Wasm { action, .. }) = (first.parent, first.owner) else {
      return children;
   };
   let registered = u32::try_from(children.len()).unwrap_or(u32::MAX);
   rows
      .iter()
      .take(MOST_SUBMENU_ROWS)
      .zip(0_u32..)
      .map(|(row, index)| {
         ActionMeta {
            id:          dynamic_row_id(parent, index),
            label:       row.label.clone(),
            icon:        mana(row.icon.as_ref()),
            danger:      row.danger,
            priority:    first.priority,
            has_visible: false,
            parent:      Some(parent),
            owner:       Owner::Wasm {
               action,
               child: Some(registered.saturating_add(index)),
            },
            kind:        first.kind,
         }
      })
      .collect()
}

fn apply_relabel(children: &mut [ActionMeta], rows: &[ChoiceSpec]) {
   if rows.len() != children.len() {
      return;
   }
   for (child, row) in children.iter_mut().zip(rows) {
      child.label.clone_from(&row.label);
      child.icon = mana(row.icon.as_ref());
      child.danger = row.danger;
   }
}

fn ask_children(owner: Owner, parent: u64, target: Target) -> Option<Vec<ChoiceSpec>> {
   match owner {
      Owner::Wasm { action, .. } => {
         phoenix_runtime::wasm_menu_children(action, target.kind(), target.id())
      },
      Owner::Js => {
         let engine = phoenix_runtime::try_engine()?;
         crate::js::ui::menu_children(&engine, parent, target.kind(), target.id())
      },
      Owner::Tab(_) => None,
   }
}

fn submenu_actions(pending: PendingSubmenu) -> Vec<ActionMeta> {
   let children: Vec<ActionMeta> = ACTIONS.read().map_or_else(
      |_| Vec::new(),
      |guard| {
         guard
            .iter()
            .filter(|child| child.parent == Some(pending.parent))
            .cloned()
            .collect()
      },
   );
   let rows = submenu_rows(&children, pending);
   fill_submenu(children, rows.as_deref())
}

unsafe extern "C" fn build_submenu(out: *mut RawMenuVec, data: *const u64) -> *mut RawMenuVec {
   if out.is_null() {
      return out;
   }
   unsafe {
      out.write(RawMenuVec::empty());
   }
   let _ = std::panic::catch_unwind(|| {
      let (Some(syms), false) = (MENU_SYMS.get(), data.is_null()) else {
         return;
      };
      let token = unsafe { ptr::read_unaligned(data) };
      let Some(pending) = SUBMENUS
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .map
         .get(&token)
         .copied()
      else {
         return;
      };
      for child in &submenu_actions(pending) {
         if let Some(mut item) = action_item(syms, child, pending.target) {
            unsafe { (syms.vec_push)(out, &raw mut item) };
         }
      }
   });
   out
}

#[cfg(arm64_desktop)]
mod arm64 {
   use std::{
      ffi::c_void,
      sync::OnceLock,
   };

   use phoenix_hook::image::{
      Image,
      sret_caller,
   };
   use phoenix_runtime::MenuTarget;

   use super::{
      MENU_SYMS,
      MenuSymbols,
      RawMenuVec,
      Target,
      active,
      append_plugin_actions,
   };

   type BuildFn = unsafe extern "C" fn(
      input: *const c_void,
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
   ) -> RawMenuVec;

   static ORIG: OnceLock<BuildFn> = OnceLock::new();
   static IDS: OnceLock<(usize, usize, usize)> = OnceLock::new();

   fn snowflake(value: u64) -> bool {
      (1 << 32..1 << 63).contains(&value)
   }

   pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
      let menu = match crate::located::MESSAGE_CONTEXT_MENU.get(ix) {
         Ok(menu) => menu,
         Err(err) => {
            log::warn!("desktop context menu: {err}, skipping");
            return;
         },
      };
      let thunks = (
         sret_caller(menu.props_new),
         sret_caller(menu.with_id),
         sret_caller(menu.with_icon),
      );
      let (Some(props_new), Some(with_id), Some(with_icon)) = thunks else {
         log::warn!("desktop context menu: no memory for the constructor thunks");
         return;
      };
      let Some(orig) = (unsafe {
         crate::hook::<BuildFn>(
            image,
            menu.build_fn,
            detour as *const () as usize,
            "desktop context menu: hook failed",
         )
      }) else {
         return;
      };
      let _ = ORIG.set(orig);
      let mut syms = unsafe {
         MenuSymbols {
            orig_build:        None,
            msg_ptr_offset:    0,
            msg_id_offset:     menu.message_id_offset,
            channel_id_offset: menu.channel_id_offset,
            props_new:         std::mem::transmute::<usize, super::PropsNewFn>(props_new),
            with_id:           std::mem::transmute::<usize, super::WithIdFn>(with_id),
            with_icon:         std::mem::transmute::<usize, super::WithIconFn>(with_icon),
            with_color:        menu
               .with_color
               .and_then(sret_caller)
               .map(|func| std::mem::transmute::<usize, super::WithColorFn>(func)),
            vec_push:          std::mem::transmute::<usize, super::VecPushFn>(menu.vec_push),
            separator_tag:     menu.separator_tag,
            layout:            menu.layout,
            id_offset:         None,
            submenu:           super::submenu(ix),
         }
      };
      syms.id_offset = super::inline_id_offset(&syms);
      let _ = MENU_SYMS.set(syms);
      let _ = IDS.set((menu.message_id_offset, menu.channel_id_offset, menu.message));
      log::info!("desktop context menu: hooked MessageContextMenu {menu:x?}");
   }

   unsafe extern "C" fn detour(
      input: *const c_void,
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
   ) -> RawMenuVec {
      let orig = *ORIG.get().expect("the detour only runs once ORIG is set");
      let active = active(MenuTarget::Message) > 0;
      let wanted = active || crate::double_click::pending();
      let ids = match (IDS.get(), input.is_null(), wanted) {
         (Some(&(id_at, channel_at, message_at)), false, true) => {
            let (id, channel, message) = unsafe {
               (
                  input.byte_add(id_at).cast::<u64>().read_unaligned(),
                  input.byte_add(channel_at).cast::<u64>().read_unaligned(),
                  input
                     .byte_add(message_at)
                     .cast::<*const u8>()
                     .read_unaligned(),
               )
            };
            if active && snowflake(id) && !message.is_null() {
               unsafe { super::remember_message(message, id) };
            }
            (snowflake(id) && snowflake(channel)).then_some((id, channel))
         },
         _ => None,
      };
      let mut out = unsafe { orig(input, a1, a2, a3, a4, a5, a6, a7, f0, f1, f2, f3) };
      if let (Some((message, channel)), Some(syms)) = (ids, MENU_SYMS.get()) {
         if let Some(press) = crate::double_click::take_press(message)
            && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
               super::press_item(syms, &raw mut out, &press.item, press.window, press.app)
            }))
            .unwrap_or(false)
         {
            crate::double_click::pressed(message);
            return out;
         }
         if crate::double_click::hidden(message) {
            out.len = 0;
            return out;
         }
         if active {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
               append_plugin_actions(syms, &raw mut out, Target::Message {
                  id:      message,
                  channel,
               });
            }));
         }
      }
      out
   }
}

fn inline_id_offset(syms: &MenuSymbols) -> Option<usize> {
   const PROBE: &[u8] = b"zq";
   let mut blank = RawMenuItem::zeroed();
   blank.put(0, syms.layout.action_tag);
   let mut named = RawMenuItem::zeroed();
   unsafe { (syms.with_id)(&raw mut named, &raw mut blank, PROBE.as_ptr(), PROBE.len()) };
   let bytes = unsafe { std::slice::from_raw_parts(named.as_mut_ptr(), syms.layout.size) };
   bytes
      .windows(PROBE.len() + 1)
      .position(|window| window[0] as usize == PROBE.len() && &window[1..] == PROBE)
}

fn press_item(
   syms: &MenuSymbols,
   vec: *mut RawMenuVec,
   id: &str,
   window: *mut c_void,
   app: *mut c_void,
) -> bool {
   type CallFn = unsafe extern "C" fn(*const u8, *const u8, *mut c_void, *mut c_void);

   let (Some(id_at), Ok(len)) = (syms.id_offset, u8::try_from(id.len())) else {
      return false;
   };
   let at = &syms.layout;
   let items = unsafe { std::slice::from_raw_parts((*vec).ptr.cast::<u8>(), (*vec).len * at.size) };
   let Some(item) = items.chunks_exact(at.size).find(|item| {
      item.get(id_at) == Some(&len)
         && item.get(id_at + 1..id_at + 1 + id.len()) == Some(id.as_bytes())
   }) else {
      log::warn!("double click: the menu has no {id:?}");
      return false;
   };
   let word = |offset: usize| {
      item.get(offset..offset + 8).map_or(0, |bytes| {
         usize::from_le_bytes(bytes.try_into().unwrap_or_default())
      })
   };
   let (rc, vtbl) = (word(at.on_click), word(at.on_click + 8) as *const RcFnVtbl);
   if word(0) as u64 != at.action_tag || word(at.on_click_tag) != 0 || rc == 0 || vtbl.is_null() {
      return false;
   }
   let mut app = app;
   unsafe {
      let align = (*vtbl).align.max(1);
      let value = (rc + 16usize.div_ceil(align) * align) as *const u8;
      let call = std::mem::transmute::<*const c_void, CallFn>((*vtbl).call);
      call(value, ptr::null(), window, (&raw mut app).cast());
   }
   unsafe { (*vec).len = 0 };
   true
}

type RoleOpenFn = unsafe extern "C" fn(usize, usize, f32, f32, *mut RawMenuVec, usize) -> usize;

static ROLE_OPEN: OnceLock<RoleOpenFn> = OnceLock::new();
const MOST_ROLE_DIGITS: usize = 20;

fn install_role_menu(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("menu::role_menu", || phoenix_sigs::locate::role_menu::role_menu(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("desktop context menu: {err}, no rows on roles");
         return;
      },
   };
   if let Some(original) = unsafe {
      crate::hook_call::<RoleOpenFn>(
         image,
         found.opened,
         role_opened as *const () as usize,
         "desktop context menu: role menu hook failed",
      )
   } {
      let _ = ROLE_OPEN.set(original);
      log::info!("desktop context menu: hooked the role menu @ {:#x}", found.opened);
   }
}

unsafe fn role_of(syms: &MenuSymbols, vec: *const RawMenuVec) -> Option<u64> {
   unsafe {
      let vec = &*vec;
      if vec.len == 0 || vec.ptr.is_null() {
         return None;
      }
      let item = vec.ptr.cast::<u8>();
      if ptr::read_unaligned(item.cast::<u64>()) != syms.layout.action_tag {
         return None;
      }
      let rc = ptr::read_unaligned(item.add(syms.layout.on_click).cast::<*const u8>());
      if rc.is_null() {
         return None;
      }
      let words = ptr::read_unaligned(rc.add(16).cast::<[usize; 3]>());
      let text = words.iter().position(|&word| word > 0xFFFF)?;
      let len = words
         .iter()
         .enumerate()
         .filter(|&(at, _)| at != text)
         .map(|(_, &word)| word)
         .min()?;
      if len == 0 || len > MOST_ROLE_DIGITS {
         return None;
      }
      let bytes = std::slice::from_raw_parts(words[text] as *const u8, len);
      std::str::from_utf8(bytes).ok()?.parse().ok()
   }
}

unsafe extern "C" fn role_opened(
   window: usize,
   menu: usize,
   x: f32,
   y: f32,
   items: *mut RawMenuVec,
   extra: usize,
) -> usize {
   let Some(&original) = ROLE_OPEN.get() else {
      return 0;
   };
   if !items.is_null()
      && active(MenuTarget::Role) > 0
      && let Some(syms) = MENU_SYMS.get()
   {
      let _ = std::panic::catch_unwind(|| {
         if let Some(role) = unsafe { role_of(syms, items) } {
            append_plugin_actions(syms, items, Target::Role(role));
         }
      });
   }
   unsafe { original(window, menu, x, y, items, extra) }
}

#[cfg(test)]
mod tests {
   use super::*;

   const PARENT: u64 = (1 << 48) + 7;

   fn child(index: u32, label: &str) -> ActionMeta {
      ActionMeta {
         id:          PARENT + 1 + u64::from(index),
         label:       label.to_owned(),
         icon:        None,
         danger:      false,
         priority:    3,
         has_visible: false,
         parent:      Some(PARENT),
         owner:       Owner::Wasm {
            action: 42,
            child:  Some(index),
         },
         kind:        MenuTarget::Channel,
      }
   }

   fn row(label: &str, icon: Option<&str>) -> ChoiceSpec {
      ChoiceSpec {
         label:  label.to_owned(),
         icon:   icon.map(|name| IconSpec::Mana(name.to_owned())),
         danger: false,
      }
   }

   #[test]
   fn a_rebuilt_menu_keeps_the_names_of_its_rows() {
      let mut table = ClickTable {
         order: VecDeque::new(),
         map:   HashMap::new(),
      };
      let click = |action| {
         PendingClick {
            action,
            target: Target::Place(MenuTarget::Folder),
            owner: None,
         }
      };
      let first = table.keep(click(1));
      let second = table.keep(click(2));
      assert_ne!(first, second);
      assert_eq!(table.keep(click(1)), first);
      assert_eq!(table.keep(click(2)), second);
      assert_eq!(table.order.len(), 2);
      for action in 10..10 + MAX_PENDING_CLICKS as u64 - 1 {
         table.keep(click(action));
      }
      assert_eq!(table.keep(click(2)), second);
      assert_ne!(table.keep(click(1)), first);
      assert_eq!(table.order.len(), table.map.len());
   }

   #[test]
   fn only_our_marks_draw_a_box_or_a_dot() {
      assert_eq!(mark_of(Some("velacord:check-on")), Some((CHECK_ROW, true)));
      assert_eq!(mark_of(Some("velacord:check-off")), Some((CHECK_ROW, false)));
      assert_eq!(mark_of(Some("velacord:radio-on")), Some((RADIO_ROW, true)));
      assert_eq!(mark_of(Some("velacord:radio-off")), Some((RADIO_ROW, false)));
      assert_eq!(mark_of(Some("Trash")), None);
      assert_eq!(mark_of(None), None);
   }

   #[test]
   fn fixed_submenus_are_only_relabelled() {
      let children = vec![child(0, "Hide"), child(1, "Show")];
      let filled = fill_submenu(children, Some(&[row("Hide them", None), row("Show them", None)]));
      let labels = filled.iter().map(|meta| meta.label.as_str()).collect::<Vec<_>>();
      assert_eq!(labels, ["Hide them", "Show them"]);
      assert_eq!(filled[1].id, PARENT + 2);
      assert!(filled.iter().all(|meta| !is_dynamic_row(meta.id)));
   }

   #[test]
   fn no_rows_keeps_the_registered_children() {
      for rows in [None, Some(&[][..])] {
         let filled = fill_submenu(vec![child(0, "Pick")], rows);
         assert_eq!(filled.len(), 1);
         assert_eq!(filled[0].label, "Pick");
         assert_eq!(filled[0].id, PARENT + 1);
      }
   }

   #[test]
   fn a_different_count_builds_the_rows_after_the_registered_ones() {
      let rows = [
         row("Later (4)", None),
         row("Work (1)", Some("CheckmarkLarge")),
         row("New category", Some("FolderPlus")),
      ];
      let filled = fill_submenu(vec![child(0, "Pick")], Some(&rows));
      assert_eq!(filled.len(), 3);
      for (index, meta) in (0_u32..).zip(&filled) {
         assert!(is_dynamic_row(meta.id));
         assert_eq!(meta.parent, Some(PARENT));
         assert_eq!(meta.kind, MenuTarget::Channel);
         assert!(matches!(
            meta.owner,
            Owner::Wasm { action: 42, child: Some(child) } if child == index + 1
         ));
      }
      assert_eq!(filled[1].icon.as_deref(), Some("CheckmarkLarge"));
      assert_eq!(filled[2].label, "New category");
      let ids = filled.iter().map(|meta| meta.id).collect::<std::collections::HashSet<_>>();
      assert_eq!(ids.len(), 3);
   }

   #[test]
   fn dynamic_rows_are_capped() {
      let rows = (0..MOST_SUBMENU_ROWS + 20)
         .map(|index| row(&format!("Row {index}"), None))
         .collect::<Vec<_>>();
      let filled = fill_submenu(vec![child(0, "Pick")], Some(&rows));
      assert_eq!(filled.len(), MOST_SUBMENU_ROWS);
   }

   #[test]
   fn script_submenus_never_grow() {
      let mut script = child(0, "Pick");
      script.owner = Owner::Js;
      let filled = fill_submenu(vec![script], Some(&[row("One", None), row("Two", None)]));
      assert_eq!(filled.len(), 1);
      assert_eq!(filled[0].label, "Pick");
   }

   #[test]
   fn registered_ids_never_look_dynamic() {
      assert!(!is_dynamic_row(PARENT));
      assert!(!is_dynamic_row((1 << 56) + 3));
      assert!(is_dynamic_row(dynamic_row_id(PARENT, 0)));
      assert_ne!(dynamic_row_id(PARENT, 0), dynamic_row_id(PARENT + 1, 0));
   }

   #[test]
   fn frozen_rows_stay_until_thawed() {
      let target = 900_001;
      let key = (PARENT, target);
      freeze_rows(key, vec![row("Later (4)", None)]);
      assert_eq!(frozen_rows(key).map(|rows| rows.len()), Some(1));
      thaw(Some(target + 1));
      assert_eq!(frozen_rows(key).map(|rows| rows.len()), Some(1));
      thaw(Some(target));
      assert!(frozen_rows(key).is_none());
   }

   const fn opened(target: u64, built: std::time::Instant, changed: bool) -> OpenMenu {
      OpenMenu { target, built, changed }
   }

   #[test]
   fn a_menu_stays_the_same_while_its_target_stays() {
      let now = std::time::Instant::now();
      let later = now + MENU_CLOSED * 2;
      assert!(same_menu(Some(&opened(900_002, now, false)), 900_002, later));
   }

   #[test]
   fn a_menu_of_a_changed_message_is_asked_again_once_it_was_closed() {
      let now = std::time::Instant::now();
      let open = opened(900_004, now, true);
      assert!(same_menu(Some(&open), 900_004, now + MENU_CLOSED / 2));
      assert!(!same_menu(Some(&open), 900_004, now + MENU_CLOSED * 2));
   }

   #[test]
   fn a_menu_counts_as_new_on_another_target() {
      let now = std::time::Instant::now();
      assert!(!same_menu(None, 900_003, now));
      assert!(!same_menu(Some(&opened(900_003, now, false)), 900_005, now));
   }
}
