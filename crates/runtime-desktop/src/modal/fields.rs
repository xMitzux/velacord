use std::{
   ffi::c_void,
   ptr,
   sync::{
      Mutex,
      OnceLock,
      atomic::{
         AtomicUsize,
         Ordering,
         fence,
      },
   },
};

use phoenix_sigs::{
   Found,
   layout,
   locate::fields::{
      ArgumentForValue,
      Field,
      FieldsWithText,
      Hint,
   },
};

use crate::{
   detour::{
      function_at,
      guarded,
   },
   gpui::{
      ClosureTable,
      Make1,
      Make2,
      RawElement,
      Scratch,
      TextRef,
      callable,
      shared_words,
   },
   host::Parts,
   located::{
      LazyMap,
      TEXT_FIELDS,
   },
   switches::locked,
};

type RawInput = Scratch<{ layout::SCRATCH_BYTES }>;
type StateOf = unsafe extern "C" fn(*mut c_void, u32, u32) -> *mut u8;
type Update = unsafe extern "C" fn(
   *mut c_void,
   *const Entity,
   *const u8,
   usize,
   *mut Write,
   *const ClosureTable,
);
type SetText = unsafe extern "C" fn(*mut c_void, *const Parts, *mut c_void, *mut Context);
type SetTextAlone = unsafe extern "C" fn(*mut c_void, *const Parts, *mut Context);
type SetTextInParts =
   unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut c_void, *mut Context);

static FIELDS: OnceLock<FieldsWithText> = OnceLock::new();

pub static SEARCH: OwnField = OwnField(Mutex::new(None));
pub static FORM: OwnField = OwnField(Mutex::new(None));

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entity {
   id:   [u32; 2],
   rest: [u64; 3],
}

const _: () = assert!(size_of::<Entity>() == layout::ENTITY);

#[repr(C, align(8))]
struct Context {
   app:  *mut c_void,
   weak: Entity,
}

#[repr(C)]
struct Write {
   entity: *const Entity,
   text:   Parts,
   window: *mut c_void,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
   pub multiline:   bool,
   pub placeholder: &'static str,
}

impl Shape {
   pub const fn line(placeholder: &'static str) -> Self {
      Self {
         multiline: false,
         placeholder,
      }
   }

   const fn field(self, found: &FieldsWithText) -> &Field {
      if self.multiline {
         &found.area
      } else {
         &found.line
      }
   }
}

pub fn has_fields() -> bool {
   FIELDS.get().is_some()
}

pub fn find(ix: &LazyMap<'_>) {
   let wrapped = |mut found: FieldsWithText| -> Found<FieldsWithText> {
      let FieldsWithText {
         line,
         area,
         state,
         weak,
         ..
      } = &mut found;
      callable([
         &mut line.state,
         &mut area.state,
         &mut state.read,
         &mut weak.make,
         &mut line.make,
         &mut line.finish,
         &mut area.make,
         &mut area.finish,
      ])?;
      Ok(found)
   };
   match TEXT_FIELDS.get(ix).and_then(wrapped) {
      Ok(found) => {
         log::info!("windows: Discord's TextInput and TextArea at {found:x?}");
         FIELDS.get_or_init(|| found);
      },
      Err(err) => log::warn!("windows: Discord's TextInput and TextArea are missing: {err}"),
   }
}

impl Entity {
   pub const fn empty() -> Self {
      Self {
         id:   [0; 2],
         rest: [0; 3],
      }
   }

   pub unsafe fn new(app: *mut c_void, window: *mut c_void, shape: Shape) -> Option<Self> {
      let found = FIELDS.get()?;
      if app.is_null() || window.is_null() {
         return None;
      }
      let new: Make2<Self, *mut c_void, *mut c_void> = function_at(shape.field(found).state);
      let mut entity = Self::empty();
      unsafe { new(&raw mut entity, app, window) };
      if let Hint::State(places) = found.hint
         && let Some(state) = unsafe { entity.state(app) }
      {
         for at in places {
            let hint = TextRef::from_static(shape.placeholder);
            unsafe { state.add(at).cast::<TextRef>().write_unaligned(hint) };
         }
      }
      Some(entity)
   }

   pub unsafe fn state(&self, app: *mut c_void) -> Option<*mut u8> {
      const GONE: usize = 1;
      let found = FIELDS.get().filter(|_| !app.is_null())?;
      let state_of: StateOf = function_at(found.state.find);
      let [low, high] = self.id;
      let state = unsafe {
         let entities = app.byte_add(found.state.entities);
         state_of(entities, low, high)
      };
      (state.addr() > GONE).then_some(state)
   }

   pub unsafe fn is_changing(&self, app: *mut c_void) -> bool {
      const NOTHING_WAITS: u8 = 0xFF;
      let place = FIELDS.get().and_then(|found| {
         let state = unsafe { self.state(app) }?;
         Some(state.wrapping_add(found.state.waiting))
      });
      place.is_some_and(|place| unsafe { place.read() } != NOTHING_WAITS)
   }

   pub unsafe fn text(&self, app: *mut c_void) -> Option<String> {
      let found = FIELDS.get()?;
      let state = unsafe { self.state(app) }?;
      let read: Make2<TextRef, *const u8, *const c_void> = function_at(found.state.read);
      let mut text = TextRef::from_static("");
      unsafe {
         read(&raw mut text, state, app);
         let copy = shared_words(&raw const text);
         return_it(found, &text);
         copy
      }
   }

   pub unsafe fn write(&self, app: *mut c_void, window: *mut c_void, text: &str) {
      const STATE: &str = "FieldState";
      static WRITE: ClosureTable = ClosureTable::holding::<Write>(written as *const c_void);
      let Some(found) = FIELDS.get() else {
         return;
      };
      if app.is_null() || window.is_null() {
         return;
      }
      let mut write = Write {
         entity: ptr::from_ref(self),
         text: Parts {
            cap: text.len(),
            ptr: text.as_ptr().expose_provenance(),
            len: text.len(),
         },
         window,
      };
      let update: Update = function_at(found.write.update);
      let (name, len) = (STATE.as_ptr(), STATE.len());
      unsafe { update(app, self, name, len, &raw mut write, &raw const WRITE) };
   }

   pub fn element(&self, shape: Shape) -> Option<RawElement> {
      const LINES: u8 = 8;
      const GIVEN: u8 = 1;
      let found = FIELDS.get()?;
      let field = shape.field(found);
      let new: Make1<RawInput, *const Self> = function_at(field.make);
      let mut input = RawInput::built(|out| unsafe { new(out, self) });
      if let Some(rows) = found.rows.filter(|_| shape.multiline) {
         input.put(rows, [GIVEN, LINES, GIVEN, LINES]);
      }
      if let Hint::Element { line, area } = found.hint {
         let place = if shape.multiline { area } else { line };
         input.put(place, TextRef::from_static(shape.placeholder));
      }
      let finish: Make1<RawElement, *mut RawInput> = function_at(field.finish);
      Some(RawElement::built(|out| unsafe {
         finish(out, &raw mut input)
      }))
   }
}

unsafe extern "C" fn written(
   write: *mut Write,
   state: *mut c_void,
   _table: *const c_void,
   app: *mut c_void,
) {
   guarded(|| {
      let (Some(found), Some(write)) = (FIELDS.get(), unsafe { write.as_ref() }) else {
         return;
      };
      if state.is_null() || app.is_null() {
         return;
      }
      let weaken: Make1<Entity, *const Entity> = function_at(found.weak.make);
      let forget: unsafe extern "C" fn(*mut u8) = function_at(found.weak.release_hold);
      let (text, set) = (&raw const write.text, found.write.set);
      let mut context = Context {
         app,
         weak: Entity::empty(),
      };
      let own = &raw mut context;
      unsafe {
         weaken(&raw mut (*own).weak, write.entity);
         match found.write.takes {
            ArgumentForValue::Borrowed => {
               function_at::<SetText>(set)(state, text, write.window, own)
            },
            ArgumentForValue::Windowless => function_at::<SetTextAlone>(set)(state, text, own),
            ArgumentForValue::Promoted => {
               let Parts { len, .. } = write.text;
               let start = write.text.start();
               function_at::<SetTextInParts>(set)(state, start, len, write.window, own);
            },
         }
         let weak = (&raw mut (*own).weak).cast::<u8>();
         forget(weak.add(found.weak.at));
      }
   });
}

unsafe fn return_it(found: &FieldsWithText, text: &TextRef) {
   if text.tag != TextRef::ARC || text.ptr.is_null() {
      return;
   }
   let count = text.ptr.cast::<c_void>().cast::<AtomicUsize>();
   if !count.is_aligned() {
      log::warn!("windows: an Arc starts at an odd address, it isn't released");
      return;
   }
   if unsafe { &*count }.fetch_sub(1, Ordering::Release) == 1 {
      fence(Ordering::Acquire);
      let drop_last: unsafe extern "C" fn(*mut (*const u8, usize)) = function_at(found.free_text);
      let mut last = (text.ptr, text.len);
      unsafe { drop_last(&raw mut last) };
   }
}

pub struct OwnField(Mutex<Option<Entity>>);

impl OwnField {
   pub unsafe fn entity(
      &self,
      app: *mut c_void,
      window: *mut c_void,
      hint: &'static str,
   ) -> Option<Entity> {
      let mut kept = locked(&self.0);
      if kept.is_none() {
         *kept = unsafe { Entity::new(app, window, Shape::line(hint)) };
      }
      *kept
   }

   pub fn text(&self, app: *mut c_void) -> Option<String> {
      let entity = (*locked(&self.0))?;
      unsafe { entity.text(app) }
   }
}

pub struct FieldOnPage {
   pub text:    String,
   pub element: RawElement,
}

pub fn field_to_search(app: *mut c_void, window: *mut c_void) -> Option<FieldOnPage> {
   const HINT: &str = "Find a plugin...";
   let entity = unsafe { SEARCH.entity(app, window, HINT) }?;
   Some(FieldOnPage {
      text:    unsafe { entity.text(app) }.unwrap_or_default(),
      element: entity.element(Shape::line(HINT))?,
   })
}
