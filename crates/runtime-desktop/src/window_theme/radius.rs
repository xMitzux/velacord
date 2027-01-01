use std::{
   cell::Cell,
   ops::Range,
   ptr,
   slice,
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         AtomicUsize,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::Surfaces;
use phoenix_sigs::locate::mana_theme::{
   SceneLayers,
   ScenePaint,
};

use super::{
   geometry::{
      self,
      QUAD_BYTES,
      mend_quads,
      radii_in_scale,
      read4,
      write4,
   },
   lists,
   panes,
   pictures,
   windows,
};
use crate::{
   arrange,
   detour::{
      Original,
      guarded,
   },
   glass::{
      self,
      Pane,
   },
   host::Parts,
   layout,
   located::{
      LazyMap,
      SCENE_DRAW,
   },
   mana_theme::{
      self,
      OverGradient,
      over_gradient,
      radius_scale,
   },
   os,
};

struct Kind {
   size:    usize,
   corners: &'static [Corners],
}

struct Corners {
   radii:  usize,
   bounds: usize,
}

const QUAD: Kind = Kind {
   size:    QUAD_BYTES,
   corners: &[Corners {
      radii:  128,
      bounds: 8,
   }],
};
const SHADOW: Kind = Kind {
   size:    112,
   corners: &[
      Corners {
         radii:  24,
         bounds: 8,
      },
      Corners {
         radii:  88,
         bounds: SHADOW_SHAPE,
      },
   ],
};
const CLIP: Kind = Kind {
   size:    64,
   corners: &[
      Corners {
         radii:  16,
         bounds: 0,
      },
      Corners {
         radii:  48,
         bounds: 32,
      },
   ],
};
const PICTURE: Kind = Kind {
   size:    pictures::PICTURE_BYTES,
   corners: &[],
};
const LETTER: Kind = Kind {
   size:    lists::LETTER_BYTES,
   corners: &[],
};
const SLIDE: Kind = Kind {
   size:    geometry::SLIDE_BYTES,
   corners: &[],
};
const LIST: usize = 3 * size_of::<usize>();
const LOOKED_AT: usize = 16;
const SHADOW_BLUR: usize = 4;
const SHADOW_COLOR: usize = 56;
const SHADOW_SHAPE: usize = 72;
const SHADOW_SHIFT: f32 = 4.0;
const MOST_SHAPES: usize = 1 << 16;
const MOST_LAYERS: usize = 1 << 8;
const DEEPEST: usize = 4;

static SCENE: OnceLock<ScenePaint> = OnceLock::new();
static DRAW: Original<abi::DrawCall> = Original::new();

thread_local! {
   static OUTER: Cell<usize> = const { Cell::new(0) };
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = match SCENE_DRAW.get(ix) {
      Ok(found) => *SCENE.get_or_init(|| found),
      Err(err) => return log::warn!("desktop themes: {err}, corners and surfaces stay usual"),
   };
   if unsafe { DRAW.at_entry(image, found.draw, abi::draw, "theme corners, drawing") } {
      log::info!(
         "theme corners: following the renderer at {:#x} (quads +{:#x})",
         found.draw,
         found.quads
      );
      if found.layers.is_none() {
         log::warn!("desktop themes: no layer list, messages keep usual corners and accents");
      }
   }
   #[cfg(windows)]
   if found.entry != found.draw {
      unsafe {
         abi::ENTRY.at_entry(
            image,
            found.entry,
            abi::enter,
            "theme corners, start of drawing",
         );
      }
   }
}

unsafe fn list_at(scene: usize, at: usize, most: usize) -> Option<Parts> {
   let place = scene.checked_add(at)?;
   if place == 0 || !place.is_multiple_of(align_of::<usize>()) {
      return None;
   }
   let list = unsafe { Parts::at(ptr::with_exposed_provenance(place)) };
   (list.ptr != 0 && list.len <= list.cap.min(most)).then_some(list)
}

unsafe fn shapes<'a>(scene: usize, at: usize, kind: &Kind) -> Option<&'a mut [u8]> {
   let list = unsafe { list_at(scene, at, MOST_SHAPES) }?;
   let bytes = list.len.checked_mul(kind.size)?;
   list
      .ptr
      .is_multiple_of(align_of::<f32>())
      .then(|| unsafe { slice::from_raw_parts_mut(list.start(), bytes) })
}

unsafe fn looks_like(scene: usize, at: usize, kind: &Kind, is_right: fn(&[u8]) -> bool) -> bool {
   unsafe { list_at(scene, at, MOST_SHAPES) }.is_some_and(|list| {
      let bytes = list.len.min(LOOKED_AT) * kind.size;
      os::copy_from_process(list.ptr, bytes).is_some_and(|bytes| is_right(&bytes))
   })
}

unsafe fn place_of_pictures(scene: usize, quads: usize) -> Option<usize> {
   const FURTHEST: usize = 10;
   static FOUND: AtomicUsize = AtomicUsize::new(0);
   let mut at = FOUND.load(Ordering::Relaxed);
   if at == 0 {
      at = (1..=FURTHEST)
         .map(|step| quads + step * LIST)
         .find(|at| unsafe { looks_like(scene, *at, &PICTURE, pictures::are_pictures) })?;
      log::info!("desktop themes: pictures are at +{at:#x}");
      FOUND.store(at, Ordering::Relaxed);
   }
   Some(at)
}

unsafe fn slides(scene: usize, quads: usize) -> Vec<[f32; 2]> {
   const FURTHEST: usize = 24;
   static FOUND: AtomicUsize = AtomicUsize::new(0);
   let mut at = FOUND.load(Ordering::Relaxed);
   if at == 0 {
      let found = (1..=FURTHEST)
         .map(|step| quads + step * LIST)
         .find(|at| unsafe { looks_like(scene, *at, &SLIDE, geometry::are_slides) });
      let Some(found) = found else {
         return Vec::new();
      };
      log::info!("desktop themes: sliding parts are at +{found:#x}");
      FOUND.store(found, Ordering::Relaxed);
      at = found;
   }
   unsafe { shapes(scene, at, &SLIDE) }.map_or_else(Vec::new, |list| geometry::slides(list))
}

unsafe fn letters<'a>(scene: usize, pictures: usize) -> [Option<&'a [u8]>; 2] {
   static ARE_KNOWN: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];
   [0, 1].map(|index| {
      let at = pictures.checked_sub((index + 1) * LIST)?;
      if !ARE_KNOWN[index].load(Ordering::Relaxed) {
         if !unsafe { looks_like(scene, at, &LETTER, lists::are_letters) } {
            return None;
         }
         log::info!("desktop themes: letters are at +{at:#x}");
         ARE_KNOWN[index].store(true, Ordering::Relaxed);
      }
      unsafe { shapes(scene, at, &LETTER) }.map(|letters| &*letters)
   })
}

unsafe fn soften(panes: &mut [Pane], scene: usize, quads: &[u8], pictures: usize, scale: f32) {
   let mut drawn = vec![lists::quads(quads)];
   drawn.extend(unsafe { shapes(scene, pictures, &PICTURE) }.map(|list| lists::pictures(list)));
   let letters = unsafe { letters(scene, pictures) };
   drawn.extend(letters.into_iter().flatten().map(lists::letters));
   lists::soften(panes, &drawn, scale);
}

unsafe fn each_layer(scene: usize, layers: SceneLayers, depth: usize, see: &mut impl FnMut(usize)) {
   let list = unsafe { list_at(scene, layers.list, MOST_LAYERS) }
      .filter(|list| depth > 0 && list.ptr.is_multiple_of(align_of::<usize>()));
   let end = |list: Parts| list.ptr.checked_add(list.len.checked_mul(layers.size)?);
   let Some((list, end)) = list.and_then(|list| Some((list, end(list)?))) else {
      return;
   };
   for layer in (list.ptr..end).step_by(layers.size) {
      see(layer);
      unsafe { each_layer(layer, layers, depth - 1, see) };
   }
}

#[derive(Default)]
struct Edits(Vec<(*mut u8, [f32; 4])>);

impl Edits {
   fn of<'a>(&'a mut self, shapes: &mut [u8]) -> impl FnMut(usize, [f32; 4]) + use<'a> {
      let start = shapes.as_mut_ptr();
      move |at, before| self.0.push((start.wrapping_add(at), before))
   }
}

impl Drop for Edits {
   fn drop(&mut self) {
      for (place, before) in self.0.drain(..).rev() {
         write4(unsafe { slice::from_raw_parts_mut(place, 16) }, 0, before);
      }
   }
}

unsafe fn round(scene: usize, at: Option<usize>, kind: &Kind, scale: f32, edits: &mut Edits) {
   let Some(shapes) = at.and_then(|at| unsafe { shapes(scene, at, kind) }) else {
      return;
   };
   let mut save = edits.of(shapes);
   if kind.size == QUAD_BYTES && scale > 1.0 {
      mend_quads(shapes, scale, &mut save);
   }
   for (index, shape) in shapes.chunks_exact_mut(kind.size).enumerate() {
      for corners in kind.corners {
         let usual = read4(shape, corners.radii);
         let own = radii_in_scale(read4(shape, corners.bounds), usual, scale);
         if own.map(f32::to_bits) != usual.map(f32::to_bits) {
            save(index * kind.size + corners.radii, usual);
            write4(shape, corners.radii, own);
         }
      }
   }
}

struct Wishes {
   scale:    Option<f32>,
   surfaces: Option<Surfaces>,
   pictures: arrange::Areas,
   over:     Option<OverGradient>,
}

impl Wishes {
   fn now() -> Option<Self> {
      let wishes = Self {
         scale:    radius_scale().filter(|scale| (scale - 1.0).abs() > 0.001),
         surfaces: arrange::surfaces(),
         pictures: arrange::picture_areas(),
         over:     over_gradient(),
      };
      let nothing = wishes.scale.is_none()
         && wishes.surfaces.is_none()
         && wishes.pictures.is_empty()
         && wishes.over.is_none();
      (!nothing).then_some(wishes)
   }

   unsafe fn apply(&self, scene: usize, found: &ScenePaint, edits: &mut Edits) {
      unsafe {
         self.color(scene, found, edits);
         let mut above = Vec::new();
         if let Some(layers) = found.layers {
            let scale = shapes(scene, found.quads, &QUAD)
               .and_then(|quads| windows::scale_of(quads, arrange::known_width()))
               .unwrap_or(1.0);
            each_layer(scene, layers, DEEPEST, &mut |layer| {
               self.accent(layer, found, edits);
               above.extend(self.glaze_layer(layer, scale, found, edits));
               self.round(layer, found, edits);
            });
         }
         let glazed = self.glaze(scene, found, above, edits);
         self.round(scene, found, edits);
         self.edge(scene, found, &glazed, edits);
      }
   }

   unsafe fn round(&self, scene: usize, found: &ScenePaint, edits: &mut Edits) {
      if let Some(scale) = self.scale {
         unsafe {
            round(scene, Some(found.quads), &QUAD, scale, edits);
            round(scene, found.shadows, &SHADOW, scale, edits);
            round(scene, found.clips, &CLIP, scale, edits);
         }
      }
   }

   unsafe fn color(&self, scene: usize, found: &ScenePaint, edits: &mut Edits) {
      const FLAT: f32 = 6.0;
      if self.surfaces.is_none() && self.over.is_none() && self.pictures.is_empty() {
         return;
      }
      let Some(quads) = (unsafe { shapes(scene, found.quads, &QUAD) }) else {
         return;
      };
      let mut save = edits.of(quads);
      let [window, _] = layout::size_of_window();
      let shadows = |most_blur| unsafe { shadows(scene, found, most_blur) };
      if let Some(surfaces) = &self.surfaces {
         windows::clear_hovers(quads, || shadows(FLAT), &mut save);
         windows::fill(quads, surfaces, || shadows(f32::INFINITY), &mut save);
      }
      if let Some(over) = self.over {
         let tinted: Vec<_> = arrange::tinted_areas().into_iter().flatten().collect();
         if over.accent.is_some() || !tinted.is_empty() {
            windows::tint(quads, over.accent, &tinted, window, &mut save);
         }
      }
      if !self.pictures.is_empty() {
         windows::uncover(quads, &self.pictures, window, &mut save);
      }
   }

   fn room<'a>(
      &self,
      surfaces: &'a Surfaces,
      shadows: &'a [[f32; 4]],
      scale: f32,
   ) -> panes::Room<'a> {
      let [card, hover] = mana_theme::card_colors();
      panes::Room {
         surfaces,
         shadows,
         solids: [
            card,
            hover,
            mana_theme::raised_color(),
            surfaces.windows | 0xFF00_0000,
         ],
         field: mana_theme::field_color(),
         panel: arrange::panel_place(),
         scale,
         corners: self.scale.unwrap_or(1.0),
         can_frost: glass::can_frost(),
         lens: glass::lens().map(|lens| [lens.soft, lens.shadow]),
         slides: Vec::new(),
      }
   }

   unsafe fn glaze_layer(
      &self,
      layer: usize,
      scale: f32,
      found: &ScenePaint,
      edits: &mut Edits,
   ) -> Vec<[f32; 4]> {
      let Some(surfaces) = self.surfaces.as_ref().filter(|_| glass::is_worn()) else {
         return Vec::new();
      };
      let Some(quads) = (unsafe { shapes(layer, found.quads, &QUAD) }) else {
         return Vec::new();
      };
      let shadows = unsafe { shadows(layer, found, f32::INFINITY) };
      let room = self.room(surfaces, &shadows, scale);
      let mut save = edits.of(quads);
      panes::glaze_layer(quads, &room, &mut save)
   }

   unsafe fn glaze(
      &self,
      scene: usize,
      found: &ScenePaint,
      above: Vec<[f32; 4]>,
      edits: &mut Edits,
   ) -> Vec<Range<usize>> {
      let Some(surfaces) = self.surfaces.as_ref().filter(|_| glass::is_worn()) else {
         return Vec::new();
      };
      let Some(quads) = (unsafe { shapes(scene, found.quads, &QUAD) }) else {
         return Vec::new();
      };
      let Some(scale) = windows::scale_of(quads, arrange::known_width()) else {
         return Vec::new();
      };
      let shadows = unsafe { shadows(scene, found, f32::INFINITY) };
      let room = panes::Room {
         slides: unsafe { slides(scene, found.quads) },
         ..self.room(surfaces, &shadows, scale)
      };
      let mut save = edits.of(quads);
      let mut glazed = panes::glaze(quads, &room, &mut save);
      drop(save);
      if let Some(tall) = glazed.panel {
         arrange::saw_panel(tall);
      }
      if glazed.is_page {
         arrange::saw_page(glazed.is_bare);
         glass::remember(glazed.floats);
      }
      if !glazed.panes.is_empty()
         && let Some(at) = unsafe { place_of_pictures(scene, found.quads) }
         && let Some(pictures) = unsafe { shapes(scene, at, &PICTURE) }
      {
         unsafe { soften(&mut glazed.panes, scene, quads, at, scale) };
         let mut save = edits.of(pictures);
         pictures::fit(pictures, &glazed.panes, scale, &mut save);
      }
      if let Some(bar) = glazed.bar
         && let Some(at) = found.shadows
         && let Some(shadows) = unsafe { shapes(scene, at, &SHADOW) }
      {
         let mut save = edits.of(shadows);
         clear_shadows_of(shadows, bar, SHADOW_SHIFT * scale, &mut save);
      }
      let laid = glass::Laid {
         panes: glazed.panes,
         above: glass::Above {
            covers: [glazed.covers, above].concat(),
            dim:    glazed.dim,
         },
      };
      if glass::lay(laid, scale, glazed.size) {
         let mut save = edits.of(quads);
         panes::open_grounds(quads, &glazed.grounds, &mut save);
      }
      glazed.edges
   }

   unsafe fn edge(
      &self,
      scene: usize,
      found: &ScenePaint,
      shapes_of_glass: &[Range<usize>],
      edits: &mut Edits,
   ) {
      let Some(strength) = glass::rim().filter(|_| !shapes_of_glass.is_empty()) else {
         return;
      };
      let Some(quads) = (unsafe { shapes(scene, found.quads, &QUAD) }) else {
         return;
      };
      let scale = windows::scale_of(quads, arrange::known_width()).unwrap_or(1.0);
      let mut save = edits.of(quads);
      panes::edge(quads, shapes_of_glass, strength, scale, &mut save);
   }

   unsafe fn accent(&self, layer: usize, found: &ScenePaint, edits: &mut Edits) {
      let accent = self.over.and_then(|over| over.accent);
      if accent.is_some()
         && let Some(quads) = unsafe { shapes(layer, found.quads, &QUAD) }
      {
         let mut save = edits.of(quads);
         let [window, _] = layout::size_of_window();
         windows::tint(quads, accent, &[], window, &mut save);
      }
   }
}

fn clear_shadows_of(
   shadows: &mut [u8],
   bar: [f32; 4],
   shift: f32,
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   let (shapes, _) = shadows.as_chunks_mut::<{ SHADOW.size }>();
   for (at, shadow) in shapes.iter_mut().enumerate() {
      let shape = read4(shadow, SHADOW_SHAPE);
      if shape
         .iter()
         .zip(bar)
         .all(|(one, two)| (one - two).abs() <= shift)
      {
         let color = read4(shadow, SHADOW_COLOR);
         save(at * SHADOW.size + SHADOW_COLOR, color);
         write4(shadow, SHADOW_COLOR, [color[0], color[1], color[2], 0.0]);
      }
   }
}

unsafe fn shadows(scene: usize, found: &ScenePaint, most_blur: f32) -> Vec<[f32; 4]> {
   let shapes = found
      .shadows
      .and_then(|at| unsafe { shapes(scene, at, &SHADOW) });
   let (shapes, _) = shapes.unwrap_or_default().as_chunks::<{ SHADOW.size }>();
   shapes
      .iter()
      .filter(|shadow| read4(*shadow, SHADOW_BLUR)[0] <= most_blur)
      .map(|shadow| read4(shadow, SHADOW_SHAPE))
      .collect()
}

unsafe fn edited(scene: usize) -> Option<Edits> {
   let found = SCENE.get().filter(|_| scene != 0 && !glass::is_beside())?;
   let wishes = Wishes::now()?;
   let mut edits = Edits::default();
   guarded(|| unsafe { wishes.apply(scene, found, &mut edits) })?;
   Some(edits)
}

unsafe fn is_part(scene: usize, inner: usize) -> bool {
   let mut part = scene == inner;
   if let Some(layers) = SCENE.get().and_then(|found| found.layers).filter(|_| !part) {
      unsafe { each_layer(scene, layers, DEEPEST, &mut |layer| part |= layer == inner) };
   }
   part
}

struct Pass {
   outer:  usize,
   _edits: Option<Edits>,
}

impl Pass {
   unsafe fn over(scene: usize) -> Self {
      let outer = OUTER.get();
      let is_inner = outer != 0 && unsafe { is_part(outer, scene) };
      let edits = if is_inner {
         None
      } else {
         OUTER.set(scene);
         unsafe { edited(scene) }
      };
      Self {
         outer,
         _edits: edits,
      }
   }
}

impl Drop for Pass {
   fn drop(&mut self) {
      OUTER.set(self.outer);
   }
}

unsafe fn drawing<T>(scene: usize, draw: impl FnOnce() -> T) -> T {
   let _pass = unsafe { Pass::over(scene) };
   draw()
}

#[cfg(windows)]
mod abi {
   use std::{
      mem,
      ptr,
   };

   use phoenix_sigs::locate::mana_theme::KeptFrame;

   use super::{
      DRAW,
      OUTER,
      Original,
      Pass,
      SCENE,
      drawing,
   };
   use crate::glass;

   struct Frame(bool);

   impl Frame {
      fn begin(renderer: usize) -> Self {
         let is_first = OUTER.get() == 0;
         if is_first {
            glass::begin(renderer);
         }
         Self(is_first)
      }
   }

   impl Drop for Frame {
      fn drop(&mut self) {
         if self.0 {
            glass::end();
         }
      }
   }

   unsafe fn forget(renderer: usize, kept: KeptFrame) {
      let drop_frame = ptr::with_exposed_provenance::<()>(kept.forget);
      let drop_frame: unsafe extern "C" fn(usize) = unsafe { mem::transmute(drop_frame) };
      unsafe {
         drop_frame(renderer + kept.frame);
         ptr::with_exposed_provenance_mut::<u8>(renderer + kept.is_stale).write(1);
      }
   }

   pub type DrawCall = unsafe extern "C" fn(usize, usize, usize, usize) -> usize;

   pub static ENTRY: Original<DrawCall> = Original::new();

   pub unsafe extern "C" fn draw(renderer: usize, scene: usize, back: usize, d: usize) -> usize {
      let _frame = Frame::begin(renderer);
      let back = glass::see_through(back);
      unsafe { drawing(scene, || DRAW.function()(renderer, scene, back, d)) }
   }

   pub unsafe extern "C" fn enter(renderer: usize, scene: usize, back: usize, d: usize) -> usize {
      let _frame = Frame::begin(renderer);
      let back = glass::see_through(back);
      let _pass = unsafe { Pass::over(scene) };
      if glass::take_stale()
         && let Some(kept) = SCENE.get().and_then(|found| found.kept)
      {
         unsafe { forget(renderer, kept) };
      }
      unsafe { ENTRY.function()(renderer, scene, back, d) }
   }
}

#[cfg(target_os = "linux")]
mod abi {
   use super::{
      DRAW,
      drawing,
   };

   #[repr(C)]
   pub struct Drawn(usize, usize);

   pub type DrawCall = unsafe extern "C" fn(usize, usize, usize, usize, usize, usize) -> Drawn;

   pub unsafe extern "C" fn draw(
      renderer: usize,
      scene: usize,
      c: usize,
      d: usize,
      e: usize,
      f: usize,
   ) -> Drawn {
      unsafe { drawing(scene, || DRAW.function()(renderer, scene, c, d, e, f)) }
   }
}

#[cfg(target_os = "macos")]
mod abi {
   use super::{
      DRAW,
      drawing,
   };

   pub type DrawCall = unsafe extern "C" fn(usize, usize);

   pub unsafe extern "C" fn draw(renderer: usize, scene: usize) {
      unsafe { drawing(scene, || DRAW.function()(renderer, scene)) }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const TREE: SceneLayers = SceneLayers { list: 8, size: 32 };

   type Layer = [usize; 4];

   fn layer(name: usize, inside: &[Layer]) -> Layer {
      let start = inside.as_ptr().expose_provenance();
      [
         name,
         inside.len(),
         if inside.is_empty() { 0 } else { start },
         inside.len(),
      ]
   }

   fn seen(scene: &Layer, depth: usize) -> Vec<usize> {
      let mut names = Vec::new();
      let mut see = |at| names.push(unsafe { ptr::with_exposed_provenance::<usize>(at).read() });
      unsafe { each_layer(scene.as_ptr().expose_provenance(), TREE, depth, &mut see) };
      names
   }

   #[test]
   fn layers_come_in_order_with_their_own_layers() {
      let deep = [layer(70, &[]), layer(80, &[])];
      let wide = [layer(50, &deep), layer(60, &[])];
      let scene = layer(10, &wide);
      assert_eq!(seen(&scene, DEEPEST), [50, 70, 80, 60]);
      assert_eq!(seen(&scene, 1), [50, 60]);
      assert!(seen(&scene, 0).is_empty());
   }

   #[test]
   fn a_layer_list_that_makes_no_sense_is_skipped() {
      let inside = [layer(50, &[])];
      let [_, _, start, _] = layer(0, &inside);
      let too_many = MOST_LAYERS + 1;
      for (cap, start, len) in [
         (1, start, 2),
         (1, 0, 1),
         (1, start + 1, 1),
         (too_many, start, too_many),
      ] {
         assert!(
            seen(&[10, cap, start, len], DEEPEST).is_empty(),
            "{cap} {len}"
         );
      }
      assert_eq!(seen(&[10, 1, start, 1], DEEPEST), [50]);
   }

   #[repr(C, align(4))]
   #[derive(Clone, Copy, Debug, PartialEq)]
   struct Shape<const SIZE: usize>([u8; SIZE]);

   impl<const SIZE: usize> Shape<SIZE> {
      fn new(sides: &[(usize, [f32; 4])]) -> Self {
         let mut shape = Self([0; SIZE]);
         for &(at, side) in sides {
            write4(&mut shape.0, at, side);
         }
         shape
      }
   }

   fn doubled<const SIZE: usize, const COUNT: usize>(
      mut shapes: [Shape<SIZE>; COUNT],
      kind: &Kind,
   ) -> [Shape<SIZE>; COUNT] {
      assert_eq!(kind.size, SIZE);
      let usual = shapes;
      let list = [COUNT, shapes.as_mut_ptr().expose_provenance(), COUNT];
      let mut edits = Edits::default();
      unsafe {
         round(
            list.as_ptr().expose_provenance(),
            Some(0),
            kind,
            2.0,
            &mut edits,
         )
      };
      let during = shapes;
      drop(edits);
      assert_eq!(shapes, usual, "not put back");
      during
   }

   fn only_differs_at<const SIZE: usize>(
      one: &Shape<SIZE>,
      two: &Shape<SIZE>,
      sides: &[usize],
   ) -> bool {
      let may = |at| sides.iter().any(|side| (*side..side + 16).contains(&at));
      (0..SIZE).all(|at| may(at) || one.0[at] == two.0[at])
   }

   #[test]
   fn a_clip_gets_the_corners_of_its_card() {
      let clip = Shape::<64>::new(&[(0, [2000.0, 700.0, 380.0, 130.0]), (16, [15.0; 4])]);
      let [during] = doubled([clip], &CLIP);
      assert_eq!(read4(&during.0, 16), [30.0; 4]);
      assert!(only_differs_at(&during, &clip, &[16]));
   }

   #[test]
   fn only_the_shadow_of_the_bar_is_taken_away() {
      const BAR: [f32; 4] = [938.0, 89.0, 670.0, 45.0];
      const CARD: [f32; 4] = [600.0, 300.0, 300.0, 200.0];
      const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 0.2];
      let shadow = |shape| Shape::<112>::new(&[(SHADOW_COLOR, BLACK), (SHADOW_SHAPE, shape)]);
      let mut shadows = [shadow([938.0, 90.0, 670.0, 46.0]), shadow(CARD)]
         .map(|shape| shape.0)
         .concat();
      let mut saved = Vec::new();
      clear_shadows_of(&mut shadows, BAR, SHADOW_SHIFT, &mut |at, color| {
         saved.push((at, color));
      });
      assert_eq!(saved, [(SHADOW_COLOR, BLACK)]);
      assert_eq!(read4(&shadows, SHADOW_COLOR), [0.0; 4]);
      assert_eq!(read4(&shadows[112..], SHADOW_COLOR), BLACK);
   }

   #[test]
   fn a_shadow_rounds_each_of_its_shapes_within_its_own_size() {
      let area = [10.0, 10.0, 200.0, 100.0];
      let shadow = Shape::<112>::new(&[
         (8, area),
         (24, [8.0; 4]),
         (SHADOW_SHAPE, [12.0, 12.0, 18.0, 90.0]),
         (88, [6.0; 4]),
      ]);
      let [during] = doubled([shadow], &SHADOW);
      assert_eq!(
         (read4(&during.0, 24), read4(&during.0, 88)),
         ([16.0; 4], [9.0; 4])
      );
      assert!(only_differs_at(&during, &shadow, &[24, 88]));
   }

   struct Piece {
      mask:   [f32; 4],
      radius: f32,
   }

   fn pieces<const COUNT: usize>(
      bounds: [f32; 4],
      look: &[(usize, [f32; 4])],
      pieces: [Piece; COUNT],
   ) -> [Shape<QUAD_BYTES>; COUNT] {
      pieces.map(|Piece { mask, radius }| {
         let mut quad = Shape::new(&[(8, bounds), (24, mask), (128, [radius; 4])]);
         for &(at, side) in look {
            write4(&mut quad.0, at, side);
         }
         quad.0[0] = 6;
         quad
      })
   }

   fn covers([x, y, wide, tall]: [f32; 4], at: [f32; 2]) -> bool {
      x <= at[0] && at[0] < x + wide && y <= at[1] && at[1] < y + tall
   }

   #[test]
   fn the_strips_of_an_outline_stay_at_its_edge() {
      let (left, top, wide) = (189.0, 277.0, 680.0);
      let usual = pieces(
         [left, top, wide, 340.0],
         &[
            (112, [0.65, 0.046_296_295, 0.576_470_6, 0.121_568_63]),
            (144, [1.0; 4]),
         ],
         [
            [left, top, wide, 3.161_316],
            [left, 613.838_7, wide, 3.161_316],
            [left, 280.161_3, 8.080_658, 333.677_37],
            [860.919_4, 280.161_3, 8.080_566, 333.677_37],
         ]
         .map(|mask| Piece { mask, radius: 12.0 }),
      );
      let during = doubled(usual, &QUAD);
      let masks = during.map(|quad| read4(&quad.0, 24));
      let drawn = |at| masks.iter().any(|mask| covers(*mask, at));
      for (quad, before) in during.iter().zip(&usual) {
         let [_, _, wide, tall] = read4(&quad.0, 24);
         assert!(wide > 0.0 && tall > 0.0, "strip gone: {masks:?}");
         assert_eq!(read4(&quad.0, 128), [24.0; 4]);
         assert!(only_differs_at(quad, before, &[24, 128]));
      }
      assert!(!drawn([529.0, 447.0]), "strip over the card: {masks:?}");
      for corner in [[200.5, 279.5], [190.5, 290.5]] {
         assert!(drawn(corner), "corner {corner:?} gone: {masks:?}");
      }
   }

   #[test]
   fn the_fill_of_a_tab_leaves_its_larger_corner_free() {
      const TAB: [f32; 4] = [906.0, 244.0, 137.0, 32.0];
      let piece = |mask, radius| Piece { mask, radius };
      let usual = pieces(TAB, &[(48, [0.0, 0.0, 1.0, 1.0])], [
         piece([913.180_36, 245.209_69, 122.639_22, 29.580_627], 0.0),
         piece([906.0, 244.0, 137.0, 1.209_686_3], 8.0),
         piece([906.0, 274.790_3, 137.0, 1.209_686_3], 8.0),
         piece([906.0, 245.209_69, 7.180_359, 29.580_627], 8.0),
         piece([1_035.819_6, 245.209_69, 7.180_42, 29.580_627], 8.0),
      ]);
      let during = doubled(usual, &QUAD);
      for (quad, before) in during.iter().zip(&usual) {
         assert!(only_differs_at(quad, before, &[24, 128]));
      }
      let filled = |right: f32, down: f32| {
         during.iter().any(|quad| {
            let [radius, ..] = read4(&quad.0, 128);
            let from_center = [right, down].map(|side| (radius - side).max(0.0));
            covers(read4(&quad.0, 24), [TAB[0] + right, TAB[1] + down])
               && from_center[0].hypot(from_center[1]) <= radius
         })
      };
      assert!(!filled(7.5, 1.5), "fill outside the round corner");
      assert!(filled(12.5, 1.5), "hole inside the round corner");
   }
}
