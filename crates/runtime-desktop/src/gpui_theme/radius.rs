use std::sync::{
   OnceLock,
   atomic::AtomicBool,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::mana_theme::{
   SceneDraw,
   SceneLayers,
};

use crate::gpui_theme::{
   geometry::{
      QUAD_SIZE,
      read4,
      repair_quad_partitions,
      scaled_radii,
      write4,
   },
   windows,
};

static SCENE: OnceLock<SceneDraw> = OnceLock::new();
pub static DRAW_HOOKED: AtomicBool = AtomicBool::new(false);

#[cfg(any(x86_desktop, arm64_desktop))]
struct NativeDraw(usize);

#[cfg(any(x86_desktop, arm64_desktop))]
impl NativeDraw {
   fn enter(renderer: usize) -> Self {
      phoenix_runtime::native::draw(renderer, true);
      Self(renderer)
   }
}

#[cfg(any(x86_desktop, arm64_desktop))]
impl Drop for NativeDraw {
   fn drop(&mut self) {
      phoenix_runtime::native::draw(self.0, false);
   }
}

struct Layout {
   size:  usize,
   radii: &'static [(usize, usize)],
}

const QUAD: Layout = Layout {
   size:  QUAD_SIZE,
   radii: &[(128, 8)],
};
const SHADOW: Layout = Layout {
   size:  112,
   radii: &[(24, 8), (88, 72)],
};
const SHADOW_BLUR: usize = 4;
const SHADOW_SHAPE: usize = 72;
const FLAT_BLUR: f32 = 6.0;
const CLIP: Layout = Layout {
   size:  64,
   radii: &[(16, 0), (48, 32)],
};
const MAX_PRIMITIVES: usize = 65_536;
const MAX_LAYERS: usize = 256;
const MAX_DEPTH: usize = 4;

struct GeometryGuard {
   saved: Vec<(*mut u8, [f32; 4])>,
}

impl Drop for GeometryGuard {
   fn drop(&mut self) {
      for &(at, orig) in self.saved.iter().rev() {
         unsafe {
            write4(std::slice::from_raw_parts_mut(at, 16), 0, orig);
         }
      }
   }
}

const unsafe fn vec_at(scene: usize, at: usize) -> Option<(usize, usize, usize)> {
   let Some(addr) = scene.checked_add(at) else {
      return None;
   };
   if addr == 0 || !addr.is_multiple_of(std::mem::align_of::<usize>()) {
      return None;
   }
   unsafe {
      let words = addr as *const usize;
      Some((words.read(), words.add(1).read(), words.add(2).read()))
   }
}

unsafe fn for_each_layer(
   scene: usize,
   layers: SceneLayers,
   depth: usize,
   visit: &mut impl FnMut(usize),
) -> Option<()> {
   let (cap, ptr, len) = unsafe { vec_at(scene, layers.list)? };
   if depth == 0
      || ptr == 0
      || len > cap
      || len > MAX_LAYERS
      || !ptr.is_multiple_of(std::mem::align_of::<usize>())
   {
      return None;
   }
   let end = ptr.checked_add(len.checked_mul(layers.size)?)?;
   for layer in (ptr..end).step_by(layers.size) {
      visit(layer);
      unsafe { for_each_layer(layer, layers, depth - 1, visit) };
   }
   Some(())
}

unsafe fn scale_list(
   scene: usize,
   at: usize,
   layout: &Layout,
   scale: f32,
   saved: &mut Vec<(*mut u8, [f32; 4])>,
) -> Option<()> {
   let (cap, ptr, len) = unsafe { vec_at(scene, at)? };
   if ptr == 0
      || len > cap
      || len > MAX_PRIMITIVES
      || !ptr.is_multiple_of(std::mem::align_of::<f32>())
   {
      return None;
   }
   let byte_len = len.checked_mul(layout.size)?;
   let base = ptr as *mut u8;
   let mut save = |offset, original| saved.push((base.wrapping_add(offset), original));
   let items = unsafe { std::slice::from_raw_parts_mut(base, byte_len) };
   if layout.size == QUAD_SIZE && scale > 1.0 {
      repair_quad_partitions(items, scale, &mut save);
   }
   for (index, item) in items.chunks_exact_mut(layout.size).enumerate() {
      for &(radii, bounds) in layout.radii {
         let orig = read4(item, radii);
         let scaled = scaled_radii(read4(item, bounds), orig, scale);
         if scaled.map(f32::to_bits) != orig.map(f32::to_bits) {
            save(index * layout.size + radii, orig);
            write4(item, radii, scaled);
         }
      }
   }
   Some(())
}

unsafe fn flat_shadows(scene: usize, shadows: Option<usize>) -> Vec<[f32; 4]> {
   unsafe { shadow_shapes(scene, shadows, FLAT_BLUR) }
}

unsafe fn shadow_shapes(scene: usize, shadows: Option<usize>, most_blur: f32) -> Vec<[f32; 4]> {
   let Some((cap, ptr, len)) = shadows.and_then(|at| unsafe { vec_at(scene, at) }) else {
      return Vec::new();
   };
   if ptr == 0 || len == 0 || len > cap || len > MAX_PRIMITIVES {
      return Vec::new();
   }
   let items = unsafe { std::slice::from_raw_parts(ptr as *const u8, len * SHADOW.size) };
   items
      .chunks_exact(SHADOW.size)
      .filter(|shadow| read4(shadow, SHADOW_BLUR)[0] <= most_blur)
      .map(|shadow| read4(shadow, SHADOW_SHAPE))
      .collect()
}

unsafe fn fill_windows(scene: usize, found: &SceneDraw, saved: &mut Vec<(*mut u8, [f32; 4])>) -> Option<()> {
   let surfaces = crate::arrange::surfaces();
   let areas = crate::arrange::picture_areas();
   let over = crate::mana_theme::over_gradient();
   if surfaces.is_none() && areas.is_empty() && over.is_none() {
      return None;
   }
   let (cap, ptr, len) = unsafe { vec_at(scene, found.quads)? };
   if ptr == 0 || len > cap || len > MAX_PRIMITIVES {
      return None;
   }
   let base = ptr as *mut u8;
   let items = unsafe { std::slice::from_raw_parts_mut(base, len.checked_mul(QUAD_SIZE)?) };
   let mut save = |at, color| saved.push((base.wrapping_add(at), color));
   if let Some(surfaces) = surfaces {
      windows::clear_hovers(items, || unsafe { flat_shadows(scene, found.shadows) }, &mut save);
      windows::fill(
         items,
         &surfaces,
         || unsafe { shadow_shapes(scene, found.shadows, f32::INFINITY) },
         &mut save,
      );
   }
   if let Some(over) = over {
      let tinted = crate::arrange::tinted_areas().into_iter().flatten().collect::<Vec<_>>();
      if over.accent.is_some() || !tinted.is_empty() {
         windows::tint(items, over.accent, &tinted, crate::layout::window_size()[0], &mut save);
      }
   }
   if !areas.is_empty() {
      windows::uncover(items, &areas, crate::layout::window_size()[0], &mut save);
   }
   Some(())
}

unsafe fn tint_layer(scene: usize, quads: usize, saved: &mut Vec<(*mut u8, [f32; 4])>) -> Option<()> {
   let accent = crate::mana_theme::over_gradient()?.accent?;
   let (cap, ptr, len) = unsafe { vec_at(scene, quads)? };
   if ptr == 0 || len > cap || len > MAX_PRIMITIVES {
      return None;
   }
   let base = ptr as *mut u8;
   let items = unsafe { std::slice::from_raw_parts_mut(base, len.checked_mul(QUAD_SIZE)?) };
   let mut save = |at, color| saved.push((base.wrapping_add(at), color));
   windows::tint(items, Some(accent), &[], crate::layout::window_size()[0], &mut save);
   Some(())
}

unsafe fn scale_shapes(scene: usize, found: &SceneDraw, scale: f32, saved: &mut Vec<(*mut u8, [f32; 4])>) {
   unsafe {
      scale_list(scene, found.quads, &QUAD, scale, saved);
      if let Some(shadows) = found.shadows {
         scale_list(scene, shadows, &SHADOW, scale, saved);
      }
      if let Some(clips) = found.clips {
         scale_list(scene, clips, &CLIP, scale, saved);
      }
   }
}

unsafe fn scale_scene_radii(scene: usize) -> Option<GeometryGuard> {
   let scale = crate::mana_theme::radius_scale()
      .filter(|scale| scale.is_finite() && (scale - 1.0).abs() > 0.001);
   if scale.is_none() && crate::arrange::surfaces().is_none()
      && crate::arrange::picture_areas().is_empty()
      && crate::mana_theme::over_gradient().is_none()
   {
      return None;
   }
   let found = SCENE.get()?;
   if scene == 0 {
      return None;
   }
   let mut guard = GeometryGuard { saved: Vec::new() };
   std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
      unsafe {
         fill_windows(scene, found, &mut guard.saved);
         if let Some(scale) = scale {
            scale_shapes(scene, found, scale, &mut guard.saved);
         }
         if let Some(layers) = found.layers {
            for_each_layer(scene, layers, MAX_DEPTH, &mut |layer| {
               tint_layer(layer, found.quads, &mut guard.saved);
               if let Some(scale) = scale {
                  scale_shapes(layer, found, scale, &mut guard.saved);
               }
            });
         }
      }
   }))
   .ok()?;
   (!guard.saved.is_empty()).then_some(guard)
}

thread_local! {
   static SCALED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct Pass {
   _guard: Option<GeometryGuard>,
   outer:  usize,
}

impl Pass {
   unsafe fn enter(scene: usize) -> Self {
      let outer = SCALED.get();
      if outer != 0 && unsafe { is_part(outer, scene) } {
         return Self {
            _guard: None,
            outer,
         };
      }
      let guard = unsafe { scale_scene_radii(scene) };
      SCALED.set(scene);
      Self {
         _guard: guard,
         outer,
      }
   }
}

impl Drop for Pass {
   fn drop(&mut self) {
      SCALED.set(self.outer);
   }
}

unsafe fn is_part(scene: usize, inner: usize) -> bool {
   let mut part = scene == inner;
   if !part && let Some(layers) = SCENE.get().and_then(|found| found.layers) {
      unsafe { for_each_layer(scene, layers, MAX_DEPTH, &mut |layer| part |= layer == inner) };
   }
   part
}

#[cfg(all(any(x86_desktop, arm64_desktop), target_os = "linux"))]
mod abi {
   use std::sync::OnceLock;

   #[repr(C)]
   pub struct DrawRet(usize, usize);

   pub type DrawFn = unsafe extern "C" fn(usize, usize, usize, usize, usize, usize) -> DrawRet;

   static ORIG_DRAW: OnceLock<DrawFn> = OnceLock::new();

   pub fn set_orig(trampoline: usize) {
      let orig = unsafe { std::mem::transmute::<usize, DrawFn>(trampoline) };
      let _ = ORIG_DRAW.set(orig);
   }

   pub unsafe extern "C" fn draw_detour(
      a0: usize,
      a1: usize,
      a2: usize,
      a3: usize,
      a4: usize,
      a5: usize,
   ) -> DrawRet {
      let Some(orig) = ORIG_DRAW.get().copied() else {
         return DrawRet(0, 0);
      };
      let _pass = unsafe { super::Pass::enter(a1) };
      let _draw = super::NativeDraw::enter(a0);
      unsafe { orig(a0, a1, a2, a3, a4, a5) }
   }
}

#[cfg(windows)]
mod abi {
   use std::sync::OnceLock;

   pub type DrawFn = unsafe extern "C" fn(usize, usize, usize, usize) -> usize;

   static ORIG_DRAW: OnceLock<DrawFn> = OnceLock::new();
   static ORIG_ENTRY: OnceLock<DrawFn> = OnceLock::new();

   fn trampoline(at: usize) -> DrawFn {
      unsafe { std::mem::transmute::<usize, DrawFn>(at) }
   }

   pub fn set_orig(at: usize) {
      let _ = ORIG_DRAW.set(trampoline(at));
   }

   pub fn set_entry_orig(at: usize) {
      let _ = ORIG_ENTRY.set(trampoline(at));
   }

   pub unsafe extern "C" fn draw_detour(a0: usize, a1: usize, a2: usize, a3: usize) -> usize {
      let Some(orig) = ORIG_DRAW.get().copied() else {
         return 0;
      };
      let _pass = unsafe { super::Pass::enter(a1) };
      let _draw = super::NativeDraw::enter(a0);
      unsafe { orig(a0, a1, a2, a3) }
   }

   pub unsafe extern "C" fn entry_detour(a0: usize, a1: usize, a2: usize, a3: usize) -> usize {
      let Some(orig) = ORIG_ENTRY.get().copied() else {
         return 0;
      };
      let _pass = unsafe { super::Pass::enter(a1) };
      unsafe { orig(a0, a1, a2, a3) }
   }
}

#[cfg(target_os = "macos")]
mod abi {
   use std::sync::OnceLock;

   pub type DrawFn = unsafe extern "C" fn(usize, usize);

   static ORIG_DRAW: OnceLock<DrawFn> = OnceLock::new();

   pub fn set_orig(trampoline: usize) {
      let orig = unsafe { std::mem::transmute::<usize, DrawFn>(trampoline) };
      let _ = ORIG_DRAW.set(orig);
   }

   pub unsafe extern "C" fn draw_detour(a0: usize, a1: usize) {
      let Some(orig) = ORIG_DRAW.get().copied() else {
         return;
      };
      let _pass = unsafe { super::Pass::enter(a1) };
      let _draw = super::NativeDraw::enter(a0);
      unsafe { orig(a0, a1) };
   }
}

#[cfg(any(x86_desktop, arm64_desktop))]
pub(super) fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::SCENE_DRAW.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("desktop themes: radius hook disabled: {err}");
         return;
      },
   };
   let _ = SCENE.set(found);
   match unsafe { image.hook_entry(found.draw, abi::draw_detour as *const () as usize) } {
      Ok(trampoline) => {
         abi::set_orig(trampoline);
         DRAW_HOOKED.store(true, std::sync::atomic::Ordering::Release);
         log::info!(
            "desktop themes: hooked renderer draw @ {:#x} for --radius-scale (quads +{:#x})",
            found.draw,
            found.quads
         );
         if found.layers.is_none() {
            log::warn!("desktop themes: accent and corners stay usual inside messages, layer list not found");
         }
      },
      Err(err) => log::warn!("desktop themes: hooking renderer draw: {err}"),
   }
   #[cfg(windows)]
   if found.entry != found.draw {
      match unsafe { image.hook_entry(found.entry, abi::entry_detour as *const () as usize) } {
         Ok(trampoline) => {
            abi::set_entry_orig(trampoline);
            log::info!(
               "desktop themes: scaling radii from draw entry @ {:#x}",
               found.entry
            );
         },
         Err(err) => log::warn!("desktop themes: hooking renderer draw entry: {err}"),
      }
   }
}

#[cfg(not(any(x86_desktop, arm64_desktop)))]
pub(super) fn install(_image: &Image<'static>, _ix: &crate::located::LazyIndex<'_>) {}

#[cfg(test)]
mod tests {
   use crate::gpui_theme::{
      geometry::{
         read4,
         write4,
      },
      radius::{
         CLIP,
         GeometryGuard,
         QUAD,
         SceneLayers,
         for_each_layer,
         scale_list,
      },
   };

   const LAYERS: SceneLayers = SceneLayers { list: 8, size: 32 };

   fn layers_of(scene: &[usize; 4], depth: usize) -> Vec<usize> {
      let mut seen = Vec::new();
      unsafe { for_each_layer(scene.as_ptr() as usize, LAYERS, depth, &mut |layer| seen.push(layer)) };
      seen
   }

   #[test]
   fn every_layer_is_visited_once_with_the_layers_inside_it() {
      let inner = [[7_usize, 0, 0, 0], [8, 0, 0, 0]];
      let outer = [[5, 4, inner.as_ptr() as usize, 2], [6, 0, 0, 0]];
      let scene = [1, 2, outer.as_ptr() as usize, 2];
      let marks = |depth| {
         layers_of(&scene, depth)
            .into_iter()
            .map(|layer| unsafe { (layer as *const usize).read() })
            .collect::<Vec<_>>()
      };
      assert_eq!(marks(4), [5, 7, 8, 6]);
      assert_eq!(marks(1), [5, 6]);
   }

   #[test]
   fn broken_layer_lists_are_left_alone() {
      let layer = [5_usize, 0, 0, 0];
      let at = layer.as_ptr() as usize;
      for scene in [[1, 1, at, 2], [1, 1, 0, 1], [1, 1, at + 1, 1], [1, 900, at, 900]] {
         assert!(layers_of(&scene, 4).is_empty());
      }
   }

   #[test]
   fn clip_shapes_follow_the_scaled_card() {
      let mut clip = [0.0_f32; 16];
      clip[..8].copy_from_slice(&[2158.0, 707.0, 385.0, 134.0, 15.0, 15.0, 15.0, 15.0]);
      let original = clip;
      let header = [1, clip.as_mut_ptr() as usize, 1];
      let mut guard = GeometryGuard { saved: Vec::new() };
      unsafe { scale_list(header.as_ptr() as usize, 0, &CLIP, 2.0, &mut guard.saved) }.unwrap();
      assert_eq!(clip[4..8], [30.0; 4]);
      assert_eq!(clip[..4], original[..4]);
      assert_eq!(clip[8..], original[8..]);
      drop(guard);
      assert_eq!(clip, original);
   }

   #[repr(align(4))]
   #[derive(Clone, Debug, PartialEq)]
   struct Quad([u8; 160]);

   const BOUNDS: [f32; 4] = [906.0, 244.0, 137.0, 32.0];

   const FILL: [([f32; 4], f32); 5] = [
      ([913.180_36, 245.209_69, 122.639_22, 29.580_627], 0.0),
      ([906.0, 244.0, 137.0, 1.209_686_3], 8.0),
      ([906.0, 274.790_3, 137.0, 1.209_686_3], 8.0),
      ([906.0, 245.209_69, 7.180_359, 29.580_627], 8.0),
      ([1_035.819_6, 245.209_69, 7.180_42, 29.580_627], 8.0),
   ];

   fn piece(mask: [f32; 4], radius: f32) -> Quad {
      let mut quad = Quad([0; 160]);
      quad.0[..4].copy_from_slice(&6_u32.to_le_bytes());
      write4(&mut quad.0, 8, BOUNDS);
      write4(&mut quad.0, 24, mask);
      write4(&mut quad.0, 128, [radius; 4]);
      quad
   }

   fn draw(quads: &mut [Quad], scale: f32, inspect: impl FnOnce(&[Quad])) {
      let original = quads.to_vec();
      let header = [quads.len(), quads.as_mut_ptr() as usize, quads.len()];
      let mut guard = GeometryGuard { saved: Vec::new() };
      unsafe { scale_list(header.as_ptr() as usize, 0, &QUAD, scale, &mut guard.saved) }.unwrap();
      for (quad, before) in quads.iter().zip(&original) {
         assert_eq!(quad.0[..24], before.0[..24]);
         assert_eq!(quad.0[40..128], before.0[40..128]);
         assert_eq!(quad.0[144..], before.0[144..]);
      }
      inspect(quads);
      drop(guard);
      assert_eq!(quads, original);
   }

   const CARD: [f32; 4] = [189.0, 277.0, 680.0, 340.0];
   const OUTLINE: [[f32; 4]; 4] = [
      [189.0, 277.0, 680.0, 3.161_316],
      [189.0, 613.838_7, 680.0, 3.161_316],
      [189.0, 280.161_3, 8.080_658, 333.677_37],
      [860.919_4, 280.161_3, 8.080_566, 333.677_37],
   ];

   #[test]
   fn doubled_outline_keeps_its_strips_off_the_card() {
      let mut quads = OUTLINE.map(|mask| {
         let mut quad = piece(mask, 12.0);
         write4(&mut quad.0, 8, CARD);
         write4(&mut quad.0, 112, [
            0.65,
            0.046_296_295,
            0.576_470_6,
            0.121_568_63,
         ]);
         write4(&mut quad.0, 144, [1.0; 4]);
         quad
      });
      draw(&mut quads, 2.0, |quads| {
         let masks = quads
            .iter()
            .map(|quad| read4(&quad.0, 24))
            .collect::<Vec<_>>();
         let covers = |px: f32, py: f32| {
            masks
               .iter()
               .any(|&[x, y, w, h]| (x..x + w).contains(&px) && (y..y + h).contains(&py))
         };
         assert!(
            masks.iter().all(|&[_, _, w, h]| w > 0.0 && h > 0.0),
            "an outline strip was emptied: {masks:?}"
         );
         assert!(
            !covers(529.0, 447.0),
            "an outline strip spans the card: {masks:?}"
         );
         assert!(
            covers(200.5, 279.5) && covers(190.5, 290.5),
            "the outline lost its doubled corner: {masks:?}"
         );
         assert!(
            quads
               .iter()
               .all(|quad| read4(&quad.0, 128).map(f32::to_bits) == [24.0_f32.to_bits(); 4])
         );
      });
   }

   #[test]
   fn doubled_tab_radius_cuts_the_corner_out_of_the_fill() {
      let mut quads = FILL.map(|(mask, radius)| {
         let mut quad = piece(mask, radius);
         write4(&mut quad.0, 48, [0.0, 0.0, 1.0, 1.0]);
         quad
      });
      draw(&mut quads, 2.0, |quads| {
         let fills_pixel = |px: f32, py: f32| {
            quads.iter().any(|quad| {
               let [left, top, width, height] = read4(&quad.0, 24);
               let radius = read4(&quad.0, 128)[0];
               (left..left + width).contains(&(px + BOUNDS[0]))
                  && (top..top + height).contains(&(py + BOUNDS[1]))
                  && (radius - px).max(0.0).hypot((radius - py).max(0.0)) <= radius
            })
         };
         assert!(
            !fills_pixel(7.5, 1.5),
            "square of fill outside the themed corner"
         );
         assert!(
            fills_pixel(12.5, 1.5),
            "missing fill inside the themed corner"
         );
      });
   }
}
