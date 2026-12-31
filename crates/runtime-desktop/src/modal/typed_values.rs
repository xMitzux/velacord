use std::{
   collections::{
      BTreeMap,
      BTreeSet,
   },
   ffi::c_void,
   mem,
   sync::Mutex,
};

use phoenix_runtime::NodeOnPage;
use phoenix_sigs::locate::hosted::slider::ShapeOfState;

use super::{
   fields::{
      Entity,
      Shape,
      has_fields,
   },
   spec::{
      DialogSection,
      OnText,
      PageDialogSpec,
   },
   work::do_for_page,
};
use crate::{
   gpui::{
      RawElement,
      hosted,
   },
   switches::locked,
};

struct Store<T> {
   live: BTreeMap<String, T>,
   free: Vec<T>,
}

impl<T> Store<T> {
   const fn empty() -> Self {
      Self {
         live: BTreeMap::new(),
         free: Vec::new(),
      }
   }

   fn free_gone(&mut self, is_gone: impl Fn(&str) -> bool) {
      let (gone, live) = mem::take(&mut self.live)
         .into_iter()
         .partition::<BTreeMap<_, _>, _>(|(id, _)| is_gone(id));
      self.live = live;
      self.free.extend(gone.into_values());
   }

   fn take_free(&mut self, fits: impl Fn(&T) -> bool) -> Option<T> {
      let at = self.free.iter().position(fits)?;
      Some(self.free.swap_remove(at))
   }
}

struct Field {
   entity:  Entity,
   shape:   Shape,
   seen:    String,
   written: Option<String>,
   filled:  u32,
   refill:  bool,
}

struct Slider {
   entity: Entity,
   set:    [f32; 4],
   seen:   f32,
}

static FIELDS: Mutex<Store<Field>> = Mutex::new(Store::empty());
static SLIDERS: Mutex<Store<Slider>> = Mutex::new(Store::empty());

impl Field {
   const fn new(entity: Entity, shape: Shape) -> Self {
      Self {
         entity,
         shape,
         seen: String::new(),
         written: None,
         filled: 0,
         refill: true,
      }
   }

   fn wrote(&mut self, text: &str) {
      self.refill = false;
      self.written = Some(text.to_owned());
   }

   fn is_new(&mut self, text: &str) -> bool {
      let before = self
         .written
         .take()
         .unwrap_or_else(|| mem::take(&mut self.seen));
      text.clone_into(&mut self.seen);
      before != text
   }

   fn next(&mut self, text: Option<String>, filled: u32) -> Next {
      let is_filled = mem::replace(&mut self.filled, filled) != filled;
      match text {
         Some(text) if self.is_new(&text) => Next::Tell(text),
         _ if is_filled => Next::Write,
         _ => Next::Keep,
      }
   }
}

#[derive(Debug, PartialEq, Eq)]
enum Next {
   Keep,
   Tell(String),
   Write,
}

fn with_field<T>(id: &str, change: impl FnOnce(&mut Field) -> T) -> Option<T> {
   locked(&FIELDS).live.get_mut(id).map(change)
}

unsafe fn entity(app: *mut c_void, window: *mut c_void, id: &str, shape: Shape) -> Option<Entity> {
   if let Some(entity) = with_field(id, |field| field.entity) {
      return Some(entity);
   }
   let spare = locked(&FIELDS).take_free(|field| field.shape == shape);
   let entity = match spare {
      Some(spare) => spare.entity,
      None => unsafe { Entity::new(app, window, shape) }?,
   };
   let field = Field::new(entity, shape);
   locked(&FIELDS).live.insert(id.to_owned(), field);
   Some(entity)
}

pub struct FieldSpec<'a> {
   pub id:        &'a str,
   pub initial:   &'a str,
   pub filled:    u32,
   pub shape:     Shape,
   pub on_change: &'a OnText,
}

impl FieldSpec<'_> {
   pub unsafe fn draw(&self, window: *mut c_void, app: *mut c_void) -> Option<RawElement> {
      let entity = unsafe { entity(app, window, self.id, self.shape) }?;
      let mut write = with_field(self.id, |field| field.refill)?;
      if !write && !unsafe { entity.is_changing(app) } {
         let text = unsafe { entity.text(app) };
         if text.is_none() {
            log::warn!("the text in page field {} can't be read", self.id);
         }
         let next = with_field(self.id, |field| field.next(text, self.filled))?;
         write = matches!(next, Next::Write);
         if let Next::Tell(text) = next {
            let on_change = self.on_change.clone();
            do_for_page(move || on_change(text));
         }
      }
      if write {
         unsafe { entity.write(app, window, self.initial) };
         with_field(self.id, |field| {
            field.wrote(self.initial);
            field.filled = self.filled;
         });
      }
      entity.element(self.shape)
   }
}

pub fn prepare_page(spec: &PageDialogSpec, app: *mut c_void, window: *mut c_void) {
   if app.is_null() || window.is_null() {
      return;
   }
   if !has_fields() {
      log::warn!("windows: Discord's fields weren't found, fields on plugin pages stay empty");
      return;
   }
   for section in &spec.sections {
      if let DialogSection::Field {
         id,
         initial,
         multiline,
         ..
      } = section
      {
         let shape = Shape {
            multiline: *multiline,
            ..Shape::line("")
         };
         if let Some(entity) = unsafe { entity(app, window, id, shape) } {
            unsafe { entity.write(app, window, initial) };
            with_field(id, |field| field.wrote(initial));
         }
      }
   }
}

pub fn clear_page_field(id: &str) {
   with_field(id, |field| field.refill = true);
}

pub fn fill_fields_again() {
   for field in locked(&FIELDS).live.values_mut() {
      field.refill = true;
   }
}

fn is_gone(id: &str, page: &str, keys: &BTreeSet<u32>) -> bool {
   let Some(key) = id.strip_prefix(page) else {
      return false;
   };
   !key.parse().is_ok_and(|key| keys.contains(&key))
}

fn names_of_fields(node: &NodeOnPage) -> BTreeSet<u32> {
   let mut keys = BTreeSet::new();
   let mut waiting = vec![node];
   while let Some(node) = waiting.pop() {
      keys.insert(node.key);
      waiting.extend(&node.children);
   }
   keys
}

pub fn id_in_tree(page: u64, key: impl std::fmt::Display) -> String {
   format!("velacord-tree-{page}-{key}")
}

fn recycle(page: u64, keys: &BTreeSet<u32>) {
   let page = id_in_tree(page, "");
   let is_gone = |id: &str| is_gone(id, &page, keys);
   locked(&SLIDERS).free_gone(is_gone);
   locked(&FIELDS).free_gone(is_gone);
}

pub fn recycle_replaced(page: u64, root: &NodeOnPage) {
   recycle(page, &names_of_fields(root));
}

pub fn recycle_page(page: u64) {
   recycle(page, &BTreeSet::new());
}

unsafe fn put(state: *mut u8, at: &ShapeOfState, [min, max, step, value]: [f32; 4]) {
   const ONE_VALUE: u32 = 0;
   unsafe {
      for (at, number) in [
         (at.least, min),
         (at.most, max),
         (at.step, step),
         (at.value, value),
      ] {
         state.add(at).cast::<f32>().write_unaligned(number);
      }
      state.add(at.kind).cast::<u32>().write_unaligned(ONE_VALUE);
   }
}

unsafe fn value_of(state: *const u8, at: &ShapeOfState) -> Option<f32> {
   unsafe {
      let holds_one = state.add(at.kind).cast::<u32>().read_unaligned() == 0;
      holds_one.then(|| state.add(at.value).cast::<f32>().read_unaligned())
   }
}

impl Store<Slider> {
   unsafe fn slider(&mut self, app: *mut c_void, id: &str, first: f32) -> Option<&mut Slider> {
      if !self.live.contains_key(id) {
         let mut entity = Entity::empty();
         if let Some(spare) = self.take_free(|_| true) {
            entity = spare.entity;
         } else if !unsafe { hosted::fresh_slider((&raw mut entity).cast(), app, first) } {
            return None;
         }
         self.live.insert(id.to_owned(), Slider {
            entity,
            set: [f32::NAN; 4],
            seen: first,
         });
      }
      self.live.get_mut(id)
   }
}

impl Slider {
   unsafe fn dragged(&mut self, state: *mut u8, at: &ShapeOfState, set: [f32; 4]) -> Option<f32> {
      if self.set.map(f32::to_bits) != set.map(f32::to_bits) {
         unsafe { put(state, at, set) };
         self.set = set;
         self.seen = set[3];
         return None;
      }
      let value = unsafe { value_of(state, at) }?;
      let is_new = value.to_bits() != self.seen.to_bits();
      self.seen = value;
      is_new.then_some(value)
   }
}

pub unsafe fn slider(app: *mut c_void, id: &str, set: [f32; 4]) -> Option<(Entity, Option<f32>)> {
   let at = hosted::slider_parts()?;
   let show = |sliders: &mut Store<Slider>| {
      let slider = unsafe { sliders.slider(app, id, set[3]) }?;
      let state = unsafe { slider.entity.state(app) }?;
      let dragged = unsafe { slider.dragged(state, &at, set) };
      Some((slider.entity, dragged))
   };
   show(&mut locked(&SLIDERS))
}

#[cfg(test)]
mod tests {
   use phoenix_runtime::KindOfPage;

   use super::*;

   fn node(key: u32, children: Vec<NodeOnPage>) -> NodeOnPage {
      NodeOnPage {
         children,
         kind: KindOfPage::Divider,
         key,
      }
   }

   #[test]
   fn only_fields_of_replaced_parts_are_used_again() {
      let keys = names_of_fields(&node(1, vec![node(2, vec![node(12, Vec::new())])]));
      assert_eq!(keys, BTreeSet::from([1, 2, 12]));
      let page = id_in_tree(7, "");
      let is_gone = |id: &str, keys: &BTreeSet<u32>| is_gone(id, &page, keys);
      assert!(!is_gone("velacord-tree-7-12", &keys));
      assert!(is_gone("velacord-tree-7-3", &keys));
      assert!(is_gone("velacord-tree-7-12", &BTreeSet::new()));
      assert!(!is_gone("velacord-tree-71-3", &keys));
      assert!(!is_gone("theme-studio-color", &keys));
   }

   #[test]
   fn what_is_gone_waits_to_be_used_again() {
      let mut store = Store::empty();
      for (id, value) in [("a-1", 1), ("a-2", 2), ("b-1", 3)] {
         store.live.insert(id.to_owned(), value);
      }
      store.free_gone(|id| id.starts_with("a-"));
      assert_eq!(store.live.keys().collect::<Vec<_>>(), ["b-1"]);
      assert_eq!(store.take_free(|value| *value == 2), Some(2));
      assert_eq!(store.take_free(|value| *value == 2), None);
      assert_eq!(store.free, [1]);
   }

   #[test]
   fn only_what_was_typed_is_new() {
      let mut field = Field::new(Entity::empty(), Shape::line(""));
      assert!(field.refill);
      field.wrote("start");
      assert!(!field.refill);
      assert!(!field.is_new("start"));
      assert!(!field.is_new("start"));
      assert!(field.is_new("start!"));
      assert!(!field.is_new("start!"));
      field.wrote("again");
      assert!(field.is_new("typed at once"));
      assert!(!field.is_new("typed at once"));
   }

   #[test]
   fn a_plugin_fills_a_field_that_is_already_there() {
      let says = |text: &str| Some(text.to_owned());
      let mut field = Field::new(Entity::empty(), Shape::line(""));
      field.wrote("");
      assert_eq!(field.next(says(""), 0), Next::Keep);
      assert_eq!(field.next(says("1"), 0), Next::Tell("1".to_owned()));
      assert_eq!(field.next(says("1"), 1), Next::Write);
      field.wrote("*");
      assert_eq!(field.next(says("*"), 1), Next::Keep);
      assert_eq!(field.next(says("*2"), 1), Next::Tell("*2".to_owned()));
      assert_eq!(field.next(None, 2), Next::Write);
   }

   #[test]
   fn what_was_typed_meanwhile_is_not_overwritten() {
      let mut field = Field::new(Entity::empty(), Shape::line(""));
      field.wrote("*");
      let typed = Some("*23".to_owned());
      assert_eq!(field.next(typed.clone(), 1), Next::Tell("*23".to_owned()));
      assert_eq!(field.next(typed.clone(), 1), Next::Keep);
      assert_eq!(field.next(typed, 2), Next::Write);
   }

   #[test]
   fn a_slider_keeps_its_one_value() {
      let at = ShapeOfState {
         kind:  0,
         value: 4,
         least: 8,
         most:  12,
         step:  16,
      };
      let mut state = [0xFF_u8; 24];
      let place = state.as_mut_ptr();
      assert_eq!(unsafe { value_of(place, &at) }, None);
      unsafe { put(place, &at, [1.0, 9.0, 0.5, 4.0]) };
      assert_eq!(unsafe { value_of(place, &at) }, Some(4.0));
      let max = unsafe { place.add(12).cast::<f32>().read_unaligned() };
      assert_eq!((max, state[20]), (9.0, 0xFF));
   }

   #[test]
   fn only_a_dragged_slider_tells_its_value() {
      let at = ShapeOfState {
         kind:  0,
         value: 4,
         least: 8,
         most:  12,
         step:  16,
      };
      let mut state = [0_u8; 24];
      let place = state.as_mut_ptr();
      let mut slider = Slider {
         entity: Entity::empty(),
         set:    [f32::NAN; 4],
         seen:   0.0,
      };
      let mut look = |set| unsafe { slider.dragged(place, &at, set) };
      let set = [0.0, 10.0, 1.0, 4.0];
      assert_eq!(look(set), None);
      assert_eq!(look(set), None);
      unsafe { put(place, &at, [0.0, 10.0, 1.0, 6.0]) };
      assert_eq!(look(set), Some(6.0));
      assert_eq!(look(set), None);
      assert_eq!(look([0.0, 10.0, 1.0, 7.0]), None);
      assert_eq!(look([0.0, 10.0, 1.0, 7.0]), None);
   }
}
