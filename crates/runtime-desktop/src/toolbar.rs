use std::{
   cell::Cell,
   ffi::c_void,
   ptr,
   sync::{
      OnceLock,
      PoisonError,
      RwLock,
      atomic::{
         AtomicBool,
         AtomicUsize,
         Ordering,
      },
      mpsc,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   layout,
   locate::channel,
};

use crate::gpui::{
   self,
   RcFnVtbl,
   Scratch,
   SharedString,
};

type ButtonFn = unsafe extern "C" fn(
   *mut u8,
   *const u8,
   usize,
   u32,
   *mut SharedString,
   u8,
   u8,
   *mut c_void,
) -> *mut u8;
type ShortButtonFn = unsafe extern "C" fn(
   *mut u8,
   *const u8,
   usize,
   u32,
   *mut SharedString,
   u8,
   *mut c_void,
) -> *mut u8;
type AppendFn = unsafe extern "C" fn(*mut u8, *mut u8, *mut u8) -> *mut u8;

#[derive(Clone)]
pub struct HeaderButton {
   pub id:       u64,
   pub icon:     u16,
   pub label:    String,
   pub priority: i32,
   element:      &'static str,
}

static BUTTON: OnceLock<ButtonFn> = OnceLock::new();
static SHORT_BUTTON: OnceLock<ShortButtonFn> = OnceLock::new();
static APPEND: OnceLock<AppendFn> = OnceLock::new();
static MEMBERS_ID: AtomicUsize = AtomicUsize::new(0);
static ON_CLICK: AtomicUsize = AtomicUsize::new(0);
static TOOLBAR_SIZE: AtomicUsize = AtomicUsize::new(0);
static READY: AtomicBool = AtomicBool::new(false);
static BUTTONS: RwLock<Vec<HeaderButton>> = RwLock::new(Vec::new());
static WORKER: OnceLock<mpsc::Sender<u64>> = OnceLock::new();

thread_local! {
   static APP: Cell<usize> = const { Cell::new(0) };
}

static CLICK_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: ptr::null(),
   size:          size_of::<u64>(),
   align:         align_of::<u64>(),
   call_once:     on_click as *const c_void,
   call_mut:      on_click as *const c_void,
   call:          on_click as *const c_void,
   extra:         ptr::null(),
};

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found =
      match crate::located::get("channel::channel_toolbar", || channel::channel_toolbar(ix)) {
         Ok(found) => found,
         Err(err) => {
            log::warn!("header buttons: {err}, none are drawn");
            return;
         },
      };
   MEMBERS_ID.store(found.members_id, Ordering::Release);
   ON_CLICK.store(found.on_click, Ordering::Release);
   TOOLBAR_SIZE.store(found.toolbar_size, Ordering::Release);
   let built = if found.flag {
      hook(
         image,
         &BUTTON,
         found.button,
         button_detour as *const () as usize,
      )
   } else {
      hook(
         image,
         &SHORT_BUTTON,
         found.button,
         short_button_detour as *const () as usize,
      )
   };
   let hooked = built
      && hook(
         image,
         &APPEND,
         found.append,
         append_detour as *const () as usize,
      );
   READY.store(hooked, Ordering::Release);
}

fn hook<F: Copy>(image: &Image<'static>, slot: &OnceLock<F>, target: usize, detour: usize) -> bool {
   let Some(original) = (unsafe { crate::hook_sret::<F>(image, target, detour, "header buttons") })
   else {
      return false;
   };
   let _ = slot.set(original);
   log::info!("header buttons: hooked @ {target:#x}");
   true
}

pub fn ready() -> bool {
   READY.load(Ordering::Acquire)
}

pub fn set(id: u64, icon: u16, label: String, priority: i32) {
   let mut buttons = BUTTONS.write().unwrap_or_else(PoisonError::into_inner);
   match buttons.iter_mut().find(|button| button.id == id) {
      Some(button) => {
         if button.icon == icon && button.label == label && button.priority == priority {
            return;
         }
         button.icon = icon;
         button.label = label;
         button.priority = priority;
      },
      None => {
         buttons.push(HeaderButton {
            id,
            icon,
            label,
            priority,
            element: gpui::intern_str(&format!("velacord-header-{id}")),
         });
      },
   }
   buttons.sort_by_key(|button| button.priority);
   drop(buttons);
   crate::accessories::invalidate_discord_windows();
}

pub fn get(id: u64) -> Option<HeaderButton> {
   BUTTONS
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .find(|button| button.id == id)
      .cloned()
}

pub fn remove(id: u64) {
   BUTTONS
      .write()
      .unwrap_or_else(PoisonError::into_inner)
      .retain(|button| button.id != id);
   crate::accessories::invalidate_discord_windows();
}

unsafe extern "C" fn button_detour(
   out: *mut u8,
   id: *const u8,
   id_len: usize,
   icon: u32,
   tooltip: *mut SharedString,
   selected: u8,
   flag: u8,
   cx: *mut c_void,
) -> *mut u8 {
   if id as usize == MEMBERS_ID.load(Ordering::Acquire) {
      APP.set(cx as usize);
   }
   let button = *BUTTON.wait();
   unsafe { button(out, id, id_len, icon, tooltip, selected, flag, cx) }
}

unsafe extern "C" fn short_button_detour(
   out: *mut u8,
   id: *const u8,
   id_len: usize,
   icon: u32,
   tooltip: *mut SharedString,
   selected: u8,
   cx: *mut c_void,
) -> *mut u8 {
   if id as usize == MEMBERS_ID.load(Ordering::Acquire) {
      APP.set(cx as usize);
   }
   let button = *SHORT_BUTTON.wait();
   unsafe { button(out, id, id_len, icon, tooltip, selected, cx) }
}

unsafe extern "C" fn append_detour(out: *mut u8, toolbar: *mut u8, button: *mut u8) -> *mut u8 {
   let append = *APPEND.wait();
   let toolbar = unsafe { append(out, toolbar, button) };
   let cx = APP.replace(0);
   if cx == 0 || toolbar.is_null() || !ready() {
      return toolbar;
   }
   let buttons = BUTTONS
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .clone();
   for button in &buttons {
      let _ = std::panic::catch_unwind(|| add(toolbar, button, cx as *mut c_void));
   }
   toolbar
}

fn add(toolbar: *mut u8, button: &HeaderButton, cx: *mut c_void) {
   let Some(append) = APPEND.get() else {
      return;
   };
   let on_click = ON_CLICK.load(Ordering::Acquire);
   let mut raw = Scratch::<{ layout::SCRATCH_CAP }>::zeroed();
   let mut out = Scratch::<{ layout::SCRATCH_CAP }>::zeroed();
   let mut tooltip = SharedString::from_str(&button.label);
   let (id, id_len, icon) = (
      button.element.as_ptr(),
      button.element.len(),
      u32::from(button.icon),
   );
   unsafe {
      match (BUTTON.get(), SHORT_BUTTON.get()) {
         (Some(build), _) => {
            build(
               raw.as_mut_ptr(),
               id,
               id_len,
               icon,
               &raw mut tooltip,
               0,
               0,
               cx,
            );
         },
         (None, Some(build)) => {
            build(raw.as_mut_ptr(), id, id_len, icon, &raw mut tooltip, 0, cx);
         },
         (None, None) => return,
      }
   }
   let handler = unsafe {
      raw.as_mut_ptr()
         .add(on_click)
         .cast::<usize>()
         .read_unaligned()
   };
   if handler == 0
      && let Some(rc) = gpui::alloc_rc_u64(button.id)
   {
      raw.put(on_click, [rc as usize, ptr::from_ref(&CLICK_VTBL) as usize]);
   }
   unsafe {
      append(out.as_mut_ptr(), toolbar, raw.as_mut_ptr());
      ptr::copy_nonoverlapping(
         out.as_mut_ptr(),
         toolbar,
         TOOLBAR_SIZE.load(Ordering::Acquire),
      );
   }
}

unsafe extern "C" fn on_click(
   data: *const u64,
   _event: *const c_void,
   _window: *mut c_void,
   _app: *mut c_void,
) {
   if data.is_null() {
      return;
   }
   let id = unsafe { data.read() };
   let _ = worker().send(id);
}

fn worker() -> &'static mpsc::Sender<u64> {
   WORKER.get_or_init(|| {
      let (tx, rx) = mpsc::channel::<u64>();
      let _ = std::thread::Builder::new()
         .name("velacord-header".to_owned())
         .spawn(move || {
            while let Ok(id) = rx.recv() {
               if id & phoenix_runtime::wasm::OWNED != 0 {
                  phoenix_runtime::wasm_button_pressed(id);
               } else if let Some(engine) = phoenix_runtime::engine() {
                  crate::js::ui::press_header_button(&engine, id);
               }
            }
         });
      tx
   })
}
