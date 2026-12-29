use std::{
   cell::Cell,
   sync::{
      Mutex,
      OnceLock,
   },
};

use phoenix_hook::image::Image;

type RowFn =
   unsafe extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize, usize) -> usize;
type NameColorFn = unsafe extern "C" fn(usize, usize, usize) -> usize;

const ROW_USER: usize = 72;
const MUTED_SLOT: usize = 0x1FC;
const CHANNEL_USER: usize = 8;
const CHANNEL_USER_AGAIN: usize = 0xE0;
const SMALLEST_ID: u64 = 1 << 32;

static ROW: OnceLock<RowFn> = OnceLock::new();
static NAME_COLOR: OnceLock<NameColorFn> = OnceLock::new();

thread_local! {
   static USER: Cell<Option<u64>> = const { Cell::new(None) };
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found = match crate::located::VOICE_NAME.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("voice name colors: {err}");
         return;
      },
   };
   let Some(name_color) = (unsafe {
      crate::hook::<NameColorFn>(
         image,
         found.name_color,
         name_color_detour as *const () as usize,
         "voice name colors: color hook failed",
      )
   }) else {
      return;
   };
   let _ = NAME_COLOR.set(name_color);
   let Some(row) = (unsafe {
      crate::hook::<RowFn>(
         image,
         found.row,
         row_detour as *const () as usize,
         "voice name colors: row hook failed",
      )
   }) else {
      return;
   };
   let _ = ROW.set(row);
   log::info!(
      "voice name colors: hooked @ {:#x}, row @ {:#x}",
      found.name_color,
      found.row
   );
   install_channel(image, found.channel);
   install_name(image, found.name);
   install_shape(image, found.shape, found.line);
   install_styles(image, found.model);
   install_styled(image, found.styled);
}

type ChannelRowFn = unsafe extern "C" fn(usize, usize, f32, usize, usize) -> usize;

static CHANNEL_ROW: OnceLock<ChannelRowFn> = OnceLock::new();
static CHANNEL_SLOTS: OnceLock<[usize; 2]> = OnceLock::new();

fn install_channel(image: &Image<'static>, channel: Option<(usize, [usize; 2])>) {
   let Some((row, slots)) = channel else {
      log::warn!(
         "voice name colors: channel rows not found, names under voice channels keep their color"
      );
      return;
   };
   let _ = CHANNEL_SLOTS.set(slots);
   let Some(original) = (unsafe {
      crate::hook::<ChannelRowFn>(
         image,
         row,
         channel_row_detour as *const () as usize,
         "voice name colors: channel row hook failed",
      )
   }) else {
      return;
   };
   let _ = CHANNEL_ROW.set(original);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::watch(crate::redraw::Target::Voice);
   log::info!(
      "voice name colors: channel rows @ {row:#x}, slots {:#x} {:#x}",
      slots[0],
      slots[1]
   );
}

unsafe extern "C" fn channel_row_detour(
   props: usize,
   theme: usize,
   scale: f32,
   a4: usize,
   a5: usize,
) -> usize {
   let row = *CHANNEL_ROW.get().expect("a detour only runs once hooked");
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::capture_listed(crate::redraw::Target::Voice);
   let user = (props != 0)
      .then(|| unsafe {
         let user = (props as *const u8)
            .add(CHANNEL_USER)
            .cast::<u64>()
            .read_unaligned();
         let again = (props as *const u8)
            .add(CHANNEL_USER_AGAIN)
            .cast::<u64>()
            .read_unaligned();
         (user == again).then_some(user)
      })
      .flatten();
   let slots = CHANNEL_SLOTS.get().and_then(|slots| {
      match slots.map(|slot| unsafe { theme_slot(theme, slot) }) {
         [Some(first), Some(second)] => Some([first, second]),
         _ => None,
      }
   });
   if let Some(colors) = unsafe { theme_slot(theme, 0) } {
      THEME_COLORS.store(colors as usize, std::sync::atomic::Ordering::Relaxed);
   }
   unsafe { with_tint(user, slots, || row(props, theme, scale, a4, a5)) }
}

unsafe fn with_tint<const N: usize>(
   user: Option<u64>,
   slots: Option<[*mut u32; N]>,
   draw: impl FnOnce() -> usize,
) -> usize {
   let tint = user
      .filter(|&user| user >= SMALLEST_ID)
      .and_then(crate::mention_colors::voice_style);
   let (Some((color, stops)), Some(slots)) = (tint, slots) else {
      return draw();
   };
   let rgba = tinted(color, stops);
   unsafe {
      let saved = slots.map(|slot| slot.read_unaligned());
      for slot in slots {
         slot.write_unaligned(rgba);
      }
      let result = draw();
      for (slot, saved) in slots.into_iter().zip(saved) {
         slot.write_unaligned(saved);
      }
      result
   }
}

type NameFn = unsafe extern "C" fn(usize, usize, usize, usize) -> usize;

static THEME_COLORS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static NAME: OnceLock<NameFn> = OnceLock::new();
static NAME_LAYOUT: OnceLock<(usize, usize)> = OnceLock::new();

fn install_name(image: &Image<'static>, name: Option<(usize, usize, usize)>) {
   let Some((name, user, hover)) = name else {
      log::warn!(
         "voice name colors: name element not found, names under voice channels keep their color"
      );
      return;
   };
   if CHANNEL_ROW.get().is_none() {
      return;
   }
   let _ = NAME_LAYOUT.set((user, hover));
   let Some(original) = (unsafe {
      crate::hook::<NameFn>(
         image,
         name,
         name_detour as *const () as usize,
         "voice name colors: name element hook failed",
      )
   }) else {
      return;
   };
   let _ = NAME.set(original);
   log::info!(
      "voice name colors: name element @ {name:#x}, user at {user:#x}, hover slot {hover:#x}"
   );
}

unsafe extern "C" fn name_detour(out: usize, data: usize, a3: usize, cx: usize) -> usize {
   let name = *NAME.get().expect("a detour only runs once hooked");
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::capture_listed(crate::redraw::Target::Voice);
   let colors = THEME_COLORS.load(std::sync::atomic::Ordering::Relaxed);
   let (Some(&(user, hover)), Some(&[first, second])) = (NAME_LAYOUT.get(), CHANNEL_SLOTS.get())
   else {
      return unsafe { name(out, data, a3, cx) };
   };
   if data == 0 || colors == 0 {
      return unsafe { name(out, data, a3, cx) };
   }
   let user = unsafe { (data as *const u8).add(user).cast::<u64>().read_unaligned() };
   let slots = [first, second, hover].map(|slot| (colors + slot) as *mut u32);
   unsafe { with_tint(Some(user), Some(slots), || name(out, data, a3, cx)) }
}

type StyledFn = unsafe extern "C" fn(usize, usize, usize, usize) -> usize;

const STYLED_USER: usize = 0x88;

static STYLED: OnceLock<StyledFn> = OnceLock::new();

fn install_styled(image: &Image<'static>, styled: Option<usize>) {
   let Some(styled) = styled else {
      log::warn!("voice name colors: styled names not found, they keep one color");
      return;
   };
   if NAME.get().is_none() || MODEL.get().is_none() {
      return;
   }
   let Some(original) = (unsafe {
      crate::hook::<StyledFn>(
         image,
         styled,
         styled_detour as *const () as usize,
         "voice name colors: styled name hook failed",
      )
   }) else {
      return;
   };
   let _ = STYLED.set(original);
   log::info!("voice name colors: styled names @ {styled:#x}");
}

unsafe extern "C" fn styled_detour(out: usize, state: usize, a3: usize, a4: usize) -> usize {
   let styled = *STYLED.get().expect("a detour only runs once hooked");
   let user = (state != 0)
      .then(|| unsafe {
         (state as *const u8)
            .add(STYLED_USER)
            .cast::<u64>()
            .read_unaligned()
      })
      .filter(|&user| user >= SMALLEST_ID)
      .filter(|&user| {
         crate::mention_colors::voice_style(user).is_some_and(|(_, stops)| !stops.is_empty())
      });
   let before = RENDERING.replace(user);
   let result = unsafe { styled(out, state, a3, a4) };
   RENDERING.set(before);
   result
}

fn tinted(color: u32, stops: Vec<u32>) -> u32 {
   let alpha = if stops.is_empty() {
      0xFF
   } else {
      remember_gradient(color, stops)
   };
   ((color & 0x00FF_FFFF) << 8) | alpha
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn row_detour(
   a1: usize,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
   a8: usize,
   a9: usize,
) -> usize {
   let row = *ROW.get().expect("a detour only runs once hooked");
   let user = (a5 != 0)
      .then(|| unsafe {
         (a5 as *const u8)
            .add(ROW_USER)
            .cast::<u64>()
            .read_unaligned()
      })
      .filter(|&user| user >= SMALLEST_ID);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::capture_listed(crate::redraw::Target::Voice);
   let before = USER.replace(user);
   let result = unsafe { row(a1, a2, a3, a4, a5, a6, a7, a8, a9) };
   USER.set(before);
   result
}

unsafe fn muted_slot(theme: usize) -> Option<*mut u32> {
   unsafe { theme_slot(theme, MUTED_SLOT) }
}

unsafe fn theme_slot(theme: usize, slot: usize) -> Option<*mut u32> {
   if theme == 0 {
      return None;
   }
   let tag = unsafe { (theme as *const usize).read_unaligned() };
   let base = unsafe { (theme as *const usize).add(1).read_unaligned() };
   if base == 0 {
      return None;
   }
   let colors = match tag {
      0 => base,
      1 => base + 0x70,
      _ => base + 0x10,
   };
   Some((colors + slot) as *mut u32)
}

unsafe extern "C" fn name_color_detour(out: usize, div: usize, captures: usize) -> usize {
   let name_color = *NAME_COLOR.get().expect("a detour only runs once hooked");
   let tint = USER.get().and_then(crate::mention_colors::voice_style);
   let Some((color, stops)) = tint.filter(|_| captures != 0) else {
      return unsafe { name_color(out, div, captures) };
   };
   let rgba = tinted(color, stops);
   unsafe {
      let fields = captures as *const usize;
      let normal = fields.add(1).read_unaligned() as *mut u32;
      let muted = muted_slot(fields.add(2).read_unaligned());
      let saved_normal = (!normal.is_null()).then(|| normal.read_unaligned());
      let saved_muted = muted.map(|slot| slot.read_unaligned());
      if saved_normal.is_some() {
         normal.write_unaligned(rgba);
      }
      if let Some(slot) = muted {
         slot.write_unaligned(rgba);
      }
      let result = name_color(out, div, captures);
      if let Some(saved) = saved_normal {
         normal.write_unaligned(saved);
      }
      if let (Some(slot), Some(saved)) = (muted, saved_muted) {
         slot.write_unaligned(saved);
      }
      result
   }
}

type ShapeFn = unsafe extern "C" fn(
   usize,
   usize,
   usize,
   f32,
   usize,
   usize,
   usize,
   f32,
   usize,
   usize,
   usize,
   usize,
) -> usize;

const GRADIENT_ALPHA: u32 = 0xFE;
const MOST_MARKS: u32 = 16;
const RUN_SIZE: usize = 144;
const RUN_LEN: usize = 64;
const MOST_RUNS: usize = 16;
const MOST_GRADIENTS: usize = 64;

static SHAPE: OnceLock<ShapeFn> = OnceLock::new();
static LINE: OnceLock<ShapeFn> = OnceLock::new();
static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static GRADIENTS: Mutex<Vec<Gradient>> = Mutex::new(Vec::new());

struct Gradient {
   tint:   u32,
   alpha:  u32,
   colors: Vec<u32>,
}

fn remember_gradient(color: u32, stops: Vec<u32>) -> u32 {
   let tint = color & 0x00FF_FFFF;
   let mut colors = vec![tint];
   colors.extend(stops.into_iter().map(|stop| stop & 0x00FF_FFFF));
   let Ok(mut known) = GRADIENTS.lock() else {
      return 0xFF;
   };
   remember_in(&mut known, tint, colors)
}

fn remember_in(known: &mut Vec<Gradient>, tint: u32, colors: Vec<u32>) -> u32 {
   if let Some(held) = known
      .iter()
      .find(|held| held.tint == tint && held.colors == colors)
   {
      return held.alpha;
   }
   let free = (0..MOST_MARKS)
      .map(|step| GRADIENT_ALPHA - step)
      .find(|alpha| {
         !known
            .iter()
            .any(|held| held.tint == tint && held.alpha == *alpha)
      });
   let alpha = match free {
      Some(alpha) => alpha,
      None => {
         let oldest = known.iter().position(|held| held.tint == tint).unwrap_or(0);
         known.remove(oldest).alpha
      },
   };
   if known.len() >= MOST_GRADIENTS {
      known.remove(0);
   }
   known.push(Gradient {
      tint,
      alpha,
      colors,
   });
   alpha
}

fn marked(alpha: f32) -> Option<u32> {
   let scaled = alpha * 255.0;
   let byte = scaled.round();
   let lowest = (GRADIENT_ALPHA + 1 - MOST_MARKS) as f32;
   let in_range = (lowest..=GRADIENT_ALPHA as f32).contains(&byte);
   (in_range && (scaled - byte).abs() < 0.25).then_some(byte as u32)
}

fn install_shape(image: &Image<'static>, shape: Option<usize>, line: Option<usize>) {
   if !cfg!(any(windows, target_os = "linux")) {
      return;
   }
   let Some(shape) = shape else {
      log::warn!("voice name colors: text shaping not found, role gradients stay solid");
      return;
   };
   let Some(original) = (unsafe {
      crate::hook::<ShapeFn>(
         image,
         shape,
         shape_detour as *const () as usize,
         "voice name colors: shape hook failed",
      )
   }) else {
      return;
   };
   let _ = SHAPE.set(original);
   log::info!("voice name colors: gradients @ {shape:#x}");
   let Some(line) = line else {
      log::warn!("voice name colors: line shaping not found, styled names stay solid");
      return;
   };
   let Some(original) = (unsafe {
      crate::hook::<ShapeFn>(
         image,
         line,
         line_detour as *const () as usize,
         "voice name colors: line hook failed",
      )
   }) else {
      return;
   };
   let _ = LINE.set(original);
   log::info!("voice name colors: line gradients @ {line:#x}");
}

fn text_bytes<'a>(text: usize) -> Option<&'a [u8]> {
   if text == 0 {
      return None;
   }
   unsafe {
      let tag = (text as *const u8).read();
      let (ptr, len) = match tag {
         0..24 => ((text + 1) as *const u8, usize::from(tag)),
         24 => {
            (
               (text as *const usize).add(1).read_unaligned() as *const u8,
               (text as *const usize).add(2).read_unaligned(),
            )
         },
         _ => {
            (
               ((text as *const usize).add(1).read_unaligned() + 16) as *const u8,
               (text as *const usize).add(2).read_unaligned(),
            )
         },
      };
      (!ptr.is_null() && len < 4096).then(|| std::slice::from_raw_parts(ptr, len))
   }
}

pub fn hsla_to_rgb([h, s, l]: [f32; 3]) -> [f32; 3] {
   if s <= 0.0 {
      return [l, l, l];
   }
   let q = if l < 0.5 {
      l * (1.0 + s)
   } else {
      l + s - l * s
   };
   let p = 2.0 * l - q;
   let channel = |t: f32| {
      let t = t.rem_euclid(1.0);
      if t < 1.0 / 6.0 {
         p + (q - p) * 6.0 * t
      } else if t < 0.5 {
         q
      } else if t < 2.0 / 3.0 {
         p + (q - p) * (2.0 / 3.0 - t) * 6.0
      } else {
         p
      }
   };
   [channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0)]
}

pub fn rgb_to_hsla([r, g, b]: [f32; 3]) -> [f32; 3] {
   let max = r.max(g).max(b);
   let min = r.min(g).min(b);
   let l = (max + min) / 2.0;
   if max == min {
      return [0.0, 0.0, l];
   }
   let d = max - min;
   let s = if l > 0.5 {
      d / (2.0 - max - min)
   } else {
      d / (max + min)
   };
   let h = if max == r {
      (g - b) / d + if g < b { 6.0 } else { 0.0 }
   } else if max == g {
      (b - r) / d + 2.0
   } else {
      (r - g) / d + 4.0
   };
   [h / 6.0, s, l]
}

fn unpack(color: u32) -> [f32; 3] {
   [16, 8, 0].map(|shift| ((color >> shift) & 0xFF) as f32 / 255.0)
}

fn gradient_for(hsla: [f32; 4]) -> Option<Vec<[f32; 3]>> {
   let alpha = marked(hsla[3])?;
   let rgb = hsla_to_rgb([hsla[0], hsla[1], hsla[2]]);
   let known = GRADIENTS.lock().ok()?;
   known
      .iter()
      .filter(|held| held.alpha == alpha)
      .map(|Gradient { tint, colors, .. }| {
         let other = unpack(*tint);
         let distance = rgb
            .iter()
            .zip(other)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
         (distance, colors)
      })
      .filter(|(distance, _)| *distance < 3.0 / 255.0)
      .min_by(|a, b| a.0.total_cmp(&b.0))
      .map(|(_, colors)| colors.iter().map(|&color| unpack(color)).collect())
}

fn blend(stops: &[[f32; 3]], t: f32) -> [f32; 3] {
   if stops.len() < 2 {
      return stops.first().copied().unwrap_or([1.0; 3]);
   }
   let span = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
   let index = (span.floor() as usize).min(stops.len() - 2);
   let local = span - index as f32;
   let (from, to) = (stops[index], stops[index + 1]);
   [0, 1, 2].map(|i| from[i] + (to[i] - from[i]) * local)
}

fn run_len(run: &[u8; RUN_SIZE]) -> usize {
   usize::from_ne_bytes(run[RUN_LEN..RUN_LEN + 8].try_into().unwrap_or_default())
}

fn run_color(run: &[u8; RUN_SIZE]) -> [f32; 4] {
   std::array::from_fn(|i| f32::from_ne_bytes(run[i * 4..i * 4 + 4].try_into().unwrap_or_default()))
}

fn split_runs(text: &[u8], runs: &[[u8; RUN_SIZE]]) -> Option<Vec<[u8; RUN_SIZE]>> {
   let mut out = Vec::new();
   let mut changed = false;
   let mut offset = 0usize;
   let mut index = 0;
   while index < runs.len() {
      let run = &runs[index];
      let color = run_color(run);
      let Some(stops) = gradient_for(color) else {
         out.push(*run);
         offset = offset.checked_add(run_len(run))?;
         index += 1;
         continue;
      };
      let group = runs[index..]
         .iter()
         .take_while(|other| run_color(other) == color)
         .count();
      let mut pieces = Vec::with_capacity(group);
      for run in &runs[index..index + group] {
         let end = offset.checked_add(run_len(run))?;
         pieces.push((run, std::str::from_utf8(text.get(offset..end)?).ok()?));
         offset = end;
      }
      let total = pieces
         .iter()
         .map(|(_, piece)| piece.chars().count())
         .sum::<usize>();
      let mut seen = 0usize;
      for (run, piece) in pieces {
         for ch in piece.chars() {
            let t = if total > 1 {
               seen as f32 / (total - 1) as f32
            } else {
               0.0
            };
            let [h, s, l] = rgb_to_hsla(blend(&stops, t));
            let mut part = *run;
            for (i, value) in [h, s, l, 1.0].into_iter().enumerate() {
               part[i * 4..i * 4 + 4].copy_from_slice(&value.to_ne_bytes());
            }
            part[RUN_LEN..RUN_LEN + 8].copy_from_slice(&ch.len_utf8().to_ne_bytes());
            out.push(part);
            seen += 1;
         }
      }
      changed = true;
      index += group;
   }
   changed.then_some(out)
}

#[allow(clippy::too_many_arguments)]
unsafe fn shaped(
   shape: ShapeFn,
   out: usize,
   this: usize,
   text: usize,
   size: f32,
   runs: usize,
   count: usize,
   a7: usize,
   a8: f32,
   rest: [usize; 4],
) -> usize {
   let [a9, a10, a11, a12] = rest;
   let wanted = runs != 0
      && (1..=MOST_RUNS).contains(&count)
      && GRADIENTS.lock().is_ok_and(|known| !known.is_empty());
   let split = wanted
      .then(|| {
         let runs = unsafe { std::slice::from_raw_parts(runs as *const [u8; RUN_SIZE], count) };
         text_bytes(text).and_then(|text| split_runs(text, runs))
      })
      .flatten();
   if split.is_some() && !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
      log::info!("voice name colors: first gradient drawn");
   }
   match split {
      Some(split) => unsafe {
         shape(
            out,
            this,
            text,
            size,
            split.as_ptr() as usize,
            split.len(),
            a7,
            a8,
            a9,
            a10,
            a11,
            a12,
         )
      },
      None => unsafe {
         shape(
            out, this, text, size, runs, count, a7, a8, a9, a10, a11, a12,
         )
      },
   }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn shape_detour(
   out: usize,
   this: usize,
   text: usize,
   size: f32,
   runs: usize,
   count: usize,
   a7: usize,
   a8: f32,
   a9: usize,
   a10: usize,
   a11: usize,
   a12: usize,
) -> usize {
   let shape = *SHAPE.get().expect("a detour only runs once hooked");
   unsafe {
      shaped(shape, out, this, text, size, runs, count, a7, a8, [
         a9, a10, a11, a12,
      ])
   }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn line_detour(
   out: usize,
   this: usize,
   text: usize,
   size: f32,
   runs: usize,
   count: usize,
   a7: usize,
   a8: f32,
   a9: usize,
   a10: usize,
   a11: usize,
   a12: usize,
) -> usize {
   let line = *LINE.get().expect("a detour only runs once hooked");
   unsafe {
      shaped(line, out, this, text, size, runs, count, a7, a8, [
         a9, a10, a11, a12,
      ])
   }
}

type RenderFn = unsafe extern "C" fn(usize, usize, usize, usize) -> usize;
type ModelFn = unsafe extern "C" fn(usize, usize, usize) -> usize;

const RENDER_USER: usize = 208;
const RENDER_USER_AGAIN: usize = 24;
const STYLE: usize = 20;
const NO_STYLE: usize = usize::MAX;

static RENDER: OnceLock<RenderFn> = OnceLock::new();
static MODEL: OnceLock<ModelFn> = OnceLock::new();

thread_local! {
   static RENDERING: Cell<Option<u64>> = const { Cell::new(None) };
}

fn install_styles(image: &Image<'static>, model: Option<(usize, usize)>) {
   let Some((render, model)) = model else {
      log::warn!("voice name colors: name styles not found, styled names keep their own colors");
      return;
   };
   let Some(original) = (unsafe {
      crate::hook::<ModelFn>(
         image,
         model,
         model_detour as *const () as usize,
         "voice name colors: style hook failed",
      )
   }) else {
      return;
   };
   let _ = MODEL.set(original);
   let Some(original) = (unsafe {
      crate::hook::<RenderFn>(
         image,
         render,
         render_detour as *const () as usize,
         "voice name colors: render hook failed",
      )
   }) else {
      return;
   };
   let _ = RENDER.set(original);
   log::info!("voice name colors: name styles @ {model:#x}, render @ {render:#x}");
}

unsafe extern "C" fn render_detour(out: usize, data: usize, a3: usize, a4: usize) -> usize {
   let render = *RENDER.get().expect("a detour only runs once hooked");
   let user = (data != 0)
      .then(|| unsafe {
         let user = (data as *const u8)
            .add(RENDER_USER)
            .cast::<u64>()
            .read_unaligned();
         let again = (data as *const u8)
            .add(RENDER_USER_AGAIN)
            .cast::<u64>()
            .read_unaligned();
         (user == again).then_some(user)
      })
      .flatten()
      .filter(|&user| user >= SMALLEST_ID);
   let before = RENDERING.replace(user);
   let result = unsafe { render(out, data, a3, a4) };
   RENDERING.set(before);
   result
}

unsafe extern "C" fn model_detour(out: usize, info: usize, theme: usize) -> usize {
   let model = *MODEL.get().expect("a detour only runs once hooked");
   let tinted = RENDERING
      .get()
      .filter(|_| info != 0)
      .and_then(crate::mention_colors::voice_style)
      .is_some();
   if !tinted {
      return unsafe { model(out, info, theme) };
   }
   let block = unsafe { (info as *mut usize).add(STYLE) };
   let saved = unsafe { block.read_unaligned() };
   if saved == NO_STYLE {
      return unsafe { model(out, info, theme) };
   }
   unsafe {
      block.write_unaligned(NO_STYLE);
      let result = model(out, info, theme);
      block.write_unaligned(saved);
      result
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn two_gradients_with_one_start_color_get_their_own_mark() {
      let mut known = Vec::new();
      let white = remember_in(&mut known, 0xFF_0000, vec![0xFF_0000, 0xFF_FFFF]);
      let pink = remember_in(&mut known, 0xFF_0000, vec![0xFF_0000, 0xFF_DBDB]);
      assert_ne!(white, pink);
      assert_eq!(
         remember_in(&mut known, 0xFF_0000, vec![0xFF_0000, 0xFF_FFFF]),
         white
      );
      assert_eq!(marked(white as f32 / 255.0), Some(white));
      assert_eq!(marked(pink as f32 / 255.0), Some(pink));
   }

   #[test]
   fn plain_colors_are_never_taken_for_a_gradient() {
      assert_eq!(marked(1.0), None);
      assert_eq!(marked(0.5), None);
      assert_eq!(marked((GRADIENT_ALPHA - MOST_MARKS) as f32 / 255.0), None);
   }

   #[test]
   fn a_full_start_color_reuses_its_oldest_mark() {
      let mut known = Vec::new();
      let first = remember_in(&mut known, 0x12_3456, vec![0x12_3456, 0]);
      for stop in 1..MOST_MARKS {
         remember_in(&mut known, 0x12_3456, vec![0x12_3456, stop]);
      }
      assert_eq!(
         remember_in(&mut known, 0x12_3456, vec![0x12_3456, 0xAB_CDEF]),
         first
      );
      assert_eq!(known.iter().filter(|held| held.alpha == first).count(), 1);
   }
}
