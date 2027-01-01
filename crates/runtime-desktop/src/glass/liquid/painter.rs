use std::{
   ffi::c_void,
   ptr::{
      null,
      null_mut,
   },
};

use windows_sys::core::{
   BOOL,
   GUID,
   HRESULT,
};

use super::{
   super::{
      Above,
      Pane,
   },
   com::{
      Com,
      ask,
   },
   ends::{
      self,
      Cut,
      Ends,
   },
};

const COVER: &[u8] = include_bytes!("../liquid.cover.bin");
const PAINT: &[u8] = include_bytes!("../liquid.paint.bin");

const TEXTURE: GUID = GUID::from_u128(0x6f15aaf2_d208_4e89_9ab4_489535d34f9c);
const TARGET: GUID = GUID::from_u128(0xdfdba067_0b8d_4865_875b_d7b4516cc164);

const MAKE_BUFFER: usize = 3;
const MAKE_TEXTURE: usize = 5;
const MAKE_VIEW: usize = 7;
const MAKE_TARGET: usize = 9;
const MAKE_VERTEX_SHADER: usize = 12;
const MAKE_PIXEL_SHADER: usize = 15;
const MAKE_SAMPLER: usize = 23;
const MAKE_RECORDER: usize = 27;

const DEVICE_OF: usize = 3;
const SET_VERTEX_CONSTANTS: usize = 7;
const SET_VIEWS: usize = 8;
const SET_PIXEL_SHADER: usize = 9;
const SET_SAMPLERS: usize = 10;
const SET_VERTEX_SHADER: usize = 11;
const DRAW: usize = 13;
const SET_CONSTANTS: usize = 16;
const SET_TOPOLOGY: usize = 24;
const SET_TARGETS: usize = 33;
const SET_BLEND: usize = 35;
const SET_VIEWPORTS: usize = 44;
const COPY_PART: usize = 46;
const UPDATE: usize = 48;
const FILL_SMALLER: usize = 54;
const PLAY: usize = 58;
const FINISH: usize = 114;

const RESOURCE_OF: usize = 7;
const ABOUT_TEXTURE: usize = 10;

const TRIANGLES: u32 = 4;
const PLAIN_COLORS: u32 = 28;
const FOR_CONSTANTS: u32 = 4;
const FOR_SHADERS: u32 = 8;
const FOR_TARGETS: u32 = 32;
const SMALLER_ONES: u32 = 1;
const SMOOTH: u32 = 0x15;
const MIRRORED: u32 = 2;
const NEVER: u32 = 1;

const MOST_PANES: usize = 24;
const ROWS: usize = 4 + 3 * MOST_PANES;
const NIGHT: [u8; 4] = [11, 12, 18, 255];

type Room = [[f32; 4]; ROWS];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
   pub bend:       f32,
   pub light:      f32,
   pub saturation: f32,
   pub scale:      f32,
   pub dim:        f32,
   pub blur:       f32,
   pub is_clear:   bool,
}

pub struct Pixels<'a> {
   pub stamp: u64,
   pub size:  [u32; 2],
   pub bytes: &'a [u8],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct TextureKind {
   pub wide:    u32,
   pub tall:    u32,
   pub levels:  u32,
   pub count:   u32,
   pub format:  u32,
   pub samples: u32,
   pub quality: u32,
   pub usage:   u32,
   pub bind:    u32,
   pub cpu:     u32,
   pub misc:    u32,
}

#[repr(C)]
struct Filled {
   start:     *const c_void,
   row:       u32,
   depth_row: u32,
}

#[repr(C)]
struct BufferKind {
   size:   u32,
   usage:  u32,
   bind:   u32,
   cpu:    u32,
   misc:   u32,
   stride: u32,
}

#[repr(C)]
struct SamplerKind {
   filter:   u32,
   address:  [u32; 3],
   bias:     f32,
   most:     u32,
   compare:  u32,
   border:   [f32; 4],
   smallest: f32,
   largest:  f32,
}

pub struct Page<'a> {
   pub window: usize,
   pub size:   [u32; 2],
   pub look:   &'a Look,
   pub panes:  &'a [Pane],
}

struct Canvas {
   window:  usize,
   size:    [u32; 2],
   format:  u32,
   texture: Com,
   target:  Com,
   view:    Com,
   drawn:   Option<(u64, Box<Room>)>,
}

struct Picture {
   stamp: u64,
   size:  [u32; 2],
   view:  Com,
}

pub struct Painter {
   device:   Com,
   recorder: Com,
   cover:    Com,
   paint:    Com,
   sampler:  Com,
   room:     Com,
   ends:     Ends,
   picture:  Option<Picture>,
   canvases: Vec<Canvas>,
}

pub(super) fn failed(what: &'static str) -> impl FnOnce(HRESULT) -> String {
   move |code| format!("{what} failed with {:#010x}", code.cast_unsigned())
}

pub fn plain_texture(view: &Com) -> Option<Com> {
   let texture = texture_of(view)?;
   let about = about_texture(&texture);
   (about.samples == 1 && about.count == 1).then_some(texture)
}

pub fn device_of(context: &Com) -> Option<Com> {
   Com::made(|out| {
      unsafe { ask!(context, DEVICE_OF, out => *mut *mut c_void; ()) };
      0
   })
   .ok()
}

pub(super) fn about_texture(texture: &Com) -> TextureKind {
   let mut kind = TextureKind::default();
   unsafe { ask!(texture, ABOUT_TEXTURE, &raw mut kind => *mut TextureKind; ()) };
   kind
}

pub(super) fn make_texture(
   device: &Com,
   kind: &TextureKind,
   filled: Option<&[u8]>,
) -> Result<Com, String> {
   let filled = filled.map(|bytes| {
      Filled {
         start:     bytes.as_ptr().cast(),
         row:       kind.wide * 4,
         depth_row: 0,
      }
   });
   let start = filled.as_ref().map_or(null(), |filled| &raw const *filled);
   Com::made(|out| unsafe {
      ask!(device, MAKE_TEXTURE, &raw const *kind => *const TextureKind, start => *const Filled,
           out => *mut *mut c_void; HRESULT)
   })
   .map_err(failed("a texture"))
}

pub(super) fn make_target(device: &Com, texture: &Com) -> Result<Com, String> {
   Com::made(|out| unsafe {
      ask!(device, MAKE_TARGET, texture.raw() => *mut c_void, null() => *const c_void,
           out => *mut *mut c_void; HRESULT)
   })
   .map_err(failed("a target"))
}

fn texture_of(target: &Com) -> Option<Com> {
   Com::made(|out| {
      unsafe { ask!(target, RESOURCE_OF, out => *mut *mut c_void; ()) };
      0
   })
   .ok()?
   .cast(&TEXTURE)
}

pub(super) fn make_shader(device: &Com, index: usize, code: &[u8]) -> Result<Com, String> {
   Com::made(|out| unsafe {
      ask!(device, index, code.as_ptr().cast() => *const c_void, code.len() => usize,
           null_mut() => *mut c_void, out => *mut *mut c_void; HRESULT)
   })
   .map_err(failed("a shader"))
}

pub(super) fn make_room(device: &Com, size: usize) -> Result<Com, String> {
   let kind = BufferKind {
      size:   u32::try_from(size).unwrap_or(0),
      usage:  0,
      bind:   FOR_CONSTANTS,
      cpu:    0,
      misc:   0,
      stride: 0,
   };
   Com::made(|out| unsafe {
      ask!(device, MAKE_BUFFER, &raw const kind => *const BufferKind, null() => *const c_void,
           out => *mut *mut c_void; HRESULT)
   })
   .map_err(failed("a buffer"))
}

fn make_view(device: &Com, texture: &Com) -> Result<Com, String> {
   Com::made(|out| unsafe {
      ask!(device, MAKE_VIEW, texture.raw() => *mut c_void, null() => *const c_void,
           out => *mut *mut c_void; HRESULT)
   })
   .map_err(failed("a view"))
}

#[expect(clippy::cast_precision_loss, reason = "window sides are small numbers")]
pub(super) const fn sides([wide, tall]: [u32; 2]) -> [f32; 2] {
   [wide as f32, tall as f32]
}

fn room(look: &Look, panes: &[Pane], picture: [f32; 4], size: [u32; 2], texels: u32) -> Box<Room> {
   let panes = &panes[..panes.len().min(MOST_PANES)];
   let mut room = Box::new([[0.0; 4]; ROWS]);
   let [wide, tall] = sides(size);
   let [texels, count] = sides([texels, u32::try_from(panes.len()).unwrap_or(0)]);
   room[0] = [wide, tall, count, texels / picture[2].max(1.0)];
   room[1] = picture;
   room[2] = [look.bend, look.light, look.saturation, look.scale];
   room[3] = [look.dim, look.blur, f32::from(u8::from(look.is_clear)), 0.0];
   for (at, pane) in panes.iter().enumerate() {
      let [_, _, wide, tall] = pane.place;
      room[4 + at] = pane.place;
      room[4 + MOST_PANES + at] = [
         pane.round.min(wide / 2.0).min(tall / 2.0),
         pane.blur.hypot(look.blur),
         pane.lens,
         pane.shadow,
      ];
      room[4 + 2 * MOST_PANES + at] = pane.tint;
   }
   room
}

impl Canvas {
   fn new(device: &Com, window: usize, size: [u32; 2], format: u32) -> Result<Self, String> {
      let [wide, tall] = size;
      let texture = make_texture(
         device,
         &TextureKind {
            wide,
            tall,
            levels: 1,
            count: 1,
            format,
            samples: 1,
            bind: FOR_TARGETS | FOR_SHADERS,
            ..TextureKind::default()
         },
         None,
      )?;
      Ok(Self {
         window,
         size,
         format,
         target: make_target(device, &texture)?,
         view: make_view(device, &texture)?,
         texture,
         drawn: None,
      })
   }
}

impl Picture {
   fn new(device: &Com, context: &Com, pixels: &Pixels) -> Result<Self, String> {
      let [wide, tall] = pixels.size;
      if pixels.bytes.len() < wide as usize * tall as usize * 4 || wide == 0 || tall == 0 {
         return Err("the wallpaper has no pixels".to_owned());
      }
      let texture = make_texture(
         device,
         &TextureKind {
            wide,
            tall,
            count: 1,
            format: PLAIN_COLORS,
            samples: 1,
            bind: FOR_SHADERS | FOR_TARGETS,
            misc: SMALLER_ONES,
            ..TextureKind::default()
         },
         None,
      )?;
      let view = make_view(device, &texture)?;
      unsafe {
         ask!(context, UPDATE, texture.raw() => *mut c_void, 0 => u32, null() => *const c_void,
              pixels.bytes.as_ptr().cast() => *const c_void, wide * 4 => u32, 0 => u32; ());
         ask!(context, FILL_SMALLER, view.raw() => *mut c_void; ());
      }
      Ok(Self {
         stamp: pixels.stamp,
         size: pixels.size,
         view,
      })
   }
}

impl Painter {
   pub fn new(device: Com) -> Result<Self, String> {
      let recorder = Com::made(|out| unsafe {
         ask!(&device, MAKE_RECORDER, 0 => u32, out => *mut *mut c_void; HRESULT)
      })
      .map_err(failed("a second context"))?;
      let kind = SamplerKind {
         filter:   SMOOTH,
         address:  [MIRRORED; 3],
         bias:     0.0,
         most:     1,
         compare:  NEVER,
         border:   [0.0; 4],
         smallest: 0.0,
         largest:  f32::MAX,
      };
      let sampler = Com::made(|out| unsafe {
         ask!(&device, MAKE_SAMPLER, &raw const kind => *const SamplerKind,
              out => *mut *mut c_void; HRESULT)
      })
      .map_err(failed("a sampler"))?;
      Ok(Self {
         recorder,
         cover: make_shader(&device, MAKE_VERTEX_SHADER, COVER)?,
         paint: make_shader(&device, MAKE_PIXEL_SHADER, PAINT)?,
         sampler,
         room: make_room(&device, size_of::<Room>())?,
         ends: Ends::new(&device)?,
         picture: None,
         canvases: Vec::new(),
         device,
      })
   }

   pub fn is_for(&self, device: &Com) -> bool {
      self.device.raw() == device.raw()
   }

   pub fn knows(&self, stamp: u64) -> bool {
      self
         .picture
         .as_ref()
         .is_some_and(|picture| picture.stamp == stamp)
   }

   pub fn take_picture(&mut self, context: &Com, pixels: &Pixels) -> Result<(), String> {
      self.picture = Some(Picture::new(&self.device, context, pixels)?);
      Ok(())
   }

   pub fn keep_windows(&mut self, is_alive: impl Fn(usize) -> bool) {
      self.canvases.retain(|canvas| is_alive(canvas.window));
   }

   pub fn over(
      &mut self,
      context: &Com,
      texture: &Com,
      page: &Page,
      place: impl FnOnce([f32; 2]) -> [f32; 4],
      parts: &[Cut],
   ) -> Result<(), String> {
      if self.picture.is_none() {
         self.take_picture(context, &Pixels {
            stamp: 0,
            size:  [1, 1],
            bytes: &NIGHT,
         })?;
      }
      let format = about_texture(texture).format;
      self.canvases.retain(|canvas| {
         canvas.window != page.window || (canvas.size == page.size && canvas.format == format)
      });
      if !self
         .canvases
         .iter()
         .any(|canvas| canvas.window == page.window)
      {
         self
            .canvases
            .push(Canvas::new(&self.device, page.window, page.size, format)?);
      }
      let canvas = self
         .canvases
         .iter_mut()
         .find(|canvas| canvas.window == page.window);
      let (Some(picture), Some(canvas)) = (&self.picture, canvas) else {
         return Err("nothing to paint on".to_owned());
      };
      let place = place(sides(page.size));
      let room = room(page.look, page.panes, place, page.size, picture.size[0]);
      let wanted = (picture.stamp, room);
      if canvas.drawn.as_ref() != Some(&wanted) {
         let (_, room) = &wanted;
         unsafe {
            ask!(context, UPDATE, self.room.raw() => *mut c_void, 0 => u32, null() => *const c_void,
                 room.as_ptr().cast() => *const c_void, 0 => u32, 0 => u32; ());
         }
         let list = record(
            &self.recorder,
            [&self.cover, &self.paint, &self.sampler, &self.room],
            &picture.view,
            canvas,
         )?;
         unsafe {
            ask!(context, PLAY, list.raw() => *mut c_void, 1 => BOOL; ());
         }
         canvas.drawn = Some(wanted);
      }
      for (rect, from) in parts {
         let Some((to, part)) = within(*rect, *from, canvas.size) else {
            continue;
         };
         unsafe {
            ask!(context, COPY_PART, texture.raw() => *mut c_void, 0 => u32, to[0] => u32,
                 to[1] => u32, 0 => u32, canvas.texture.raw() => *mut c_void, 0 => u32,
                 part.as_ptr() => *const u32; ());
         }
      }
      Ok(())
   }

   pub fn soften(
      &self,
      context: &Com,
      view: &Com,
      page: &Page,
      above: &Above,
      parts: &[Cut],
   ) -> Result<(), String> {
      let spots = ends::spots(page.panes, parts, page.look.scale);
      let canvas = self
         .canvases
         .iter()
         .find(|canvas| canvas.window == page.window);
      let (Some(canvas), false) = (canvas, spots.is_empty()) else {
         return Ok(());
      };
      let target = view.cast(&TARGET).ok_or("the window is no target")?;
      let texture = texture_of(&target).ok_or("the window has no texture")?;
      let TextureKind { wide, tall, .. } = about_texture(&texture);
      let room = ends::room(&spots, above, [wide, tall], page.look.scale);
      self.ends.fill(context, &room);
      let list = record_ends(
         &self.recorder,
         &self.ends,
         canvas,
         &target,
         [wide, tall],
         spots.len(),
      )?;
      unsafe {
         ask!(context, PLAY, list.raw() => *mut c_void, 1 => BOOL; ());
      }
      Ok(())
   }
}

fn within(
   [left, top, right, bottom]: [i32; 4],
   [x, y]: [i32; 2],
   size: [u32; 2],
) -> Option<([u32; 2], [u32; 6])> {
   let to = [u32::try_from(left).ok()?, u32::try_from(top).ok()?];
   let [x, y] = [u32::try_from(x).ok()?, u32::try_from(y).ok()?];
   let wide = u32::try_from(right - left)
      .ok()?
      .min(size[0].checked_sub(x)?);
   let tall = u32::try_from(bottom - top)
      .ok()?
      .min(size[1].checked_sub(y)?);
   (wide > 0 && tall > 0).then_some((to, [x, y, 0, x + wide, y + tall, 1]))
}

fn record(
   recorder: &Com,
   [cover, paint, sampler, room]: [&Com; 4],
   picture: &Com,
   canvas: &Canvas,
) -> Result<Com, String> {
   let [wide, tall] = sides(canvas.size);
   let viewport = [0.0, 0.0, wide, tall, 0.0, 1.0_f32];
   let one = |object: &Com| [object.raw()];
   let (target, picture, sampler, room) =
      (one(&canvas.target), one(picture), one(sampler), one(room));
   type Many = *const *mut c_void;
   unsafe {
      ask!(recorder, SET_TARGETS, 1 => u32, target.as_ptr() => Many, null_mut() => *mut c_void; ());
      ask!(recorder, SET_VIEWPORTS, 1 => u32, viewport.as_ptr() => *const f32; ());
      ask!(recorder, SET_TOPOLOGY, TRIANGLES => u32; ());
      ask!(recorder, SET_VERTEX_SHADER, cover.raw() => *mut c_void, null() => Many, 0 => u32; ());
      ask!(recorder, SET_PIXEL_SHADER, paint.raw() => *mut c_void, null() => Many, 0 => u32; ());
      ask!(recorder, SET_VIEWS, 0 => u32, 1 => u32, picture.as_ptr() => Many; ());
      ask!(recorder, SET_SAMPLERS, 0 => u32, 1 => u32, sampler.as_ptr() => Many; ());
      ask!(recorder, SET_CONSTANTS, 0 => u32, 1 => u32, room.as_ptr() => Many; ());
      ask!(recorder, DRAW, 3 => u32, 0 => u32; ());
   }
   Com::made(|out| unsafe { ask!(recorder, FINISH, 0 => BOOL, out => *mut *mut c_void; HRESULT) })
      .map_err(failed("the recording"))
}

fn record_ends(
   recorder: &Com,
   ends: &Ends,
   canvas: &Canvas,
   target: &Com,
   size: [u32; 2],
   count: usize,
) -> Result<Com, String> {
   let [wide, tall] = sides(size);
   let viewport = [0.0, 0.0, wide, tall, 0.0, 1.0_f32];
   let one = |object: &Com| [object.raw()];
   let (target, view, room) = (one(target), one(&canvas.view), one(&ends.room));
   let corners = u32::try_from(6 * count).unwrap_or(0);
   type Many = *const *mut c_void;
   unsafe {
      ask!(recorder, SET_TARGETS, 1 => u32, target.as_ptr() => Many, null_mut() => *mut c_void; ());
      ask!(recorder, SET_BLEND, ends.blend.raw() => *mut c_void, null() => *const f32,
           u32::MAX => u32; ());
      ask!(recorder, SET_VIEWPORTS, 1 => u32, viewport.as_ptr() => *const f32; ());
      ask!(recorder, SET_TOPOLOGY, TRIANGLES => u32; ());
      ask!(recorder, SET_VERTEX_SHADER, ends.strip.raw() => *mut c_void, null() => Many, 0 => u32; ());
      ask!(recorder, SET_PIXEL_SHADER, ends.fade.raw() => *mut c_void, null() => Many, 0 => u32; ());
      ask!(recorder, SET_VIEWS, 0 => u32, 1 => u32, view.as_ptr() => Many; ());
      ask!(recorder, SET_VERTEX_CONSTANTS, 1 => u32, 1 => u32, room.as_ptr() => Many; ());
      ask!(recorder, SET_CONSTANTS, 1 => u32, 1 => u32, room.as_ptr() => Many; ());
      ask!(recorder, DRAW, corners => u32, 0 => u32; ());
   }
   Com::made(|out| unsafe { ask!(recorder, FINISH, 0 => BOOL, out => *mut *mut c_void; HRESULT) })
      .map_err(failed("the recording of the ends"))
}

#[cfg(test)]
mod tests {
   use windows_sys::{
      Win32::System::LibraryLoader::{
         GetProcAddress,
         LoadLibraryW,
      },
      s,
      w,
   };

   use super::*;

   const SOFTWARE: i32 = 5;
   const VERSION: u32 = 7;
   const COPY_ALL: usize = 47;
   const MAP: usize = 14;
   const TARGETS_NOW: usize = 89;
   const CLEAR: usize = 50;
   const READ_BACK: u32 = 3;
   const FOR_READING: u32 = 0x2_0000;
   const WINDOW: [u32; 2] = [640, 400];

   type Make = unsafe extern "system" fn(
      *mut c_void,
      i32,
      *mut c_void,
      u32,
      *const i32,
      u32,
      u32,
      *mut *mut c_void,
      *mut i32,
      *mut *mut c_void,
   ) -> HRESULT;

   #[repr(C)]
   struct Mapped {
      start: *const u8,
      row:   u32,
      depth: u32,
   }

   fn software_device() -> (Com, Com) {
      let make: Make = unsafe {
         let library = LoadLibraryW(w!("d3d11.dll"));
         std::mem::transmute(GetProcAddress(library, s!("D3D11CreateDevice")).expect("Direct3D 11"))
      };
      let mut context = null_mut();
      let device = Com::made(|device| unsafe {
         make(
            null_mut(),
            SOFTWARE,
            null_mut(),
            0,
            null(),
            0,
            VERSION,
            device,
            null_mut(),
            &raw mut context,
         )
      })
      .expect("a device without a graphics card");
      let context = Com::made(|out| {
         unsafe { *out = context };
         0
      })
      .expect("its context");
      (device, context)
   }

   fn kind(usage: u32, bind: u32, cpu: u32) -> TextureKind {
      let [wide, tall] = WINDOW;
      TextureKind {
         wide,
         tall,
         levels: 1,
         count: 1,
         format: PLAIN_COLORS,
         samples: 1,
         usage,
         bind,
         cpu,
         ..TextureKind::default()
      }
   }

   fn read(device: &Com, context: &Com, texture: &Com) -> Vec<[u8; 4]> {
      let copy = make_texture(device, &kind(READ_BACK, 0, FOR_READING), None).expect("a copy");
      let mut mapped = Mapped {
         start: null(),
         row:   0,
         depth: 0,
      };
      unsafe {
         ask!(context, COPY_ALL, copy.raw() => *mut c_void, texture.raw() => *mut c_void; ());
         let answer = ask!(context, MAP, copy.raw() => *mut c_void, 0 => u32, 1 => u32, 0 => u32,
                           &raw mut mapped => *mut Mapped; HRESULT);
         assert_eq!(answer, 0);
      }
      let [wide, tall] = WINDOW.map(|side| side as usize);
      (0..tall)
         .flat_map(|line| {
            let row = unsafe {
               std::slice::from_raw_parts(mapped.start.add(line * mapped.row as usize), wide * 4)
            };
            row.as_chunks::<4>().0.to_vec()
         })
         .collect()
   }

   fn stripes() -> Vec<u8> {
      let [wide, tall] = WINDOW;
      (0..tall)
         .flat_map(|_| 0..wide)
         .flat_map(|x| {
            if x / 40 % 2 == 0 {
               [230, 120, 40, 255]
            } else {
               [20, 60, 160, 255]
            }
         })
         .collect()
   }

   #[test]
   fn a_piece_never_leaves_the_window() {
      let all = [100, 80];
      assert_eq!(
         within([1, 47, 31, 67], [60, 50], all),
         Some(([1, 47], [60, 50, 0, 90, 70, 1]))
      );
      assert_eq!(
         within([0, 0, 101, 81], [0, 0], all),
         Some(([0, 0], [0, 0, 0, 100, 80, 1]))
      );
      assert_eq!(within([0, 0, 10, 10], [100, 0], all), None);
      assert_eq!(within([0, 0, 10, 10], [-1, 0], all), None);
      assert_eq!(within([5, 5, 5, 9], [0, 0], all), None);
   }

   #[test]
   fn a_pane_bends_the_wallpaper_and_leaves_the_rest_alone() {
      let (device, context) = software_device();
      let window = make_texture(&device, &kind(0, FOR_TARGETS, 0), None).expect("a window");
      let target = make_target(&device, &window).expect("its target");
      let before = [target.raw()];
      unsafe {
         ask!(&context, SET_TARGETS, 1 => u32, before.as_ptr() => *const *mut c_void,
              null_mut() => *mut c_void; ());
      }
      let mut painter = Painter::new(device_of(&context).expect("a device")).expect("a painter");
      assert!(painter.is_for(&device));
      let picture = stripes();
      painter
         .take_picture(&context, &Pixels {
            stamp: 7,
            size:  WINDOW,
            bytes: &picture,
         })
         .expect("the wallpaper");
      assert!(painter.knows(7));
      let look = Look {
         bend: 1.0,
         light: 1.0,
         saturation: 1.45,
         scale: 1.0,
         ..Look::default()
      };
      let pane = Pane {
         place:     [100.0, 60.0, 300.0, 280.0],
         round:     36.0,
         tint:      [0.04, 0.05, 0.08, 0.45],
         blur:      9.0,
         lens:      1.0,
         shadow:    0.3,
         fade:      40.0,
         start:     [0.0; 2],
         is_framed: false,
      };
      let whole = ([0, 0, 640, 400], [0, 0]);
      let over = |painter: &mut Painter, panes: &[Pane], parts: &[([i32; 4], [i32; 2])]| {
         let page = Page {
            window: 1,
            size: WINDOW,
            look: &look,
            panes,
         };
         let texture = plain_texture(&target).expect("a plain window");
         painter
            .over(
               &context,
               &texture,
               &page,
               |[wide, tall]| [0.0, 0.0, wide, tall],
               parts,
            )
            .expect("a frame");
         read(&device, &context, &window)
      };
      let plain = over(&mut painter, &[], &[whole]);
      let glass = over(&mut painter, &[pane], &[whole]);
      let again = over(&mut painter, &[pane], &[whole]);
      let at = |x: usize, y: usize| y * WINDOW[0] as usize + x;
      assert_eq!(plain[at(60, 20)], [20, 60, 160, 255]);
      assert_eq!(plain[at(20, 200)], [230, 120, 40, 255]);
      assert_eq!(glass[at(600, 20)], plain[at(600, 20)]);
      assert_ne!(glass[at(250, 200)], plain[at(250, 200)]);
      let light = |pixel: [u8; 4]| pixel[..3].iter().map(|side| u32::from(*side)).sum::<u32>();
      assert!(
         light(glass[at(250, 61)]) > light(glass[at(250, 200)]) + 60,
         "a bright upper edge"
      );
      assert!(
         light(glass[at(250, 345)]) < light(plain[at(250, 345)]),
         "a shadow below"
      );
      assert!(glass == again, "the same frame twice");
      let piece = over(&mut painter, &[pane], &[([10, 20, 60, 50], [230, 190])]);
      assert_eq!(piece[at(10, 20)], glass[at(230, 190)]);
      assert_eq!(piece[at(59, 49)], glass[at(279, 219)]);
      assert_eq!(piece[at(60, 49)], glass[at(60, 49)]);
      over(&mut painter, &[pane], &[whole]);
      let green = [0.0, 1.0, 0.0, 1.0_f32];
      unsafe {
         ask!(&context, CLEAR, target.raw() => *mut c_void, green.as_ptr() => *const f32; ());
      }
      let page = Page {
         window: 1,
         size:   WINDOW,
         look:   &look,
         panes:  &[pane],
      };
      let menu = Above {
         covers: vec![[300.0, 280.0, 200.0, 100.0]],
         dim:    [0.0; 4],
      };
      painter
         .soften(&context, &target, &page, &menu, &[whole])
         .expect("soft ends");
      let soft = read(&device, &context, &window);
      let grass = [0, 255, 0, 255];
      assert_eq!(soft[at(200, 290)], grass, "above the end nothing changes");
      assert_eq!(
         soft[at(200, 338)],
         glass[at(200, 338)],
         "at the end only glass is left"
      );
      assert_eq!(
         soft[at(101, 338)],
         glass[at(101, 338)],
         "and nothing sticks out of the corner"
      );
      assert_eq!(
         soft[at(200, 345)],
         glass[at(200, 345)],
         "nothing of a list hangs out below its pane"
      );
      assert_eq!(soft[at(200, 360)], grass, "further below nothing changes");
      assert_eq!(soft[at(90, 338)], grass, "beside the pane nothing changes");
      assert_eq!(soft[at(350, 330)], grass, "a menu above it stays whole");
      let [_, middle, ..] = soft[at(200, 316)];
      assert!(
         middle < 255 && middle > glass[at(200, 316)][1],
         "it fades in between"
      );
      painter.keep_windows(|window| window != 1);
      assert!(painter.canvases.is_empty());
      let mut now = [null_mut::<c_void>()];
      unsafe {
         ask!(&context, TARGETS_NOW, 1 => u32, now.as_mut_ptr() => *mut *mut c_void,
              null_mut() => *mut c_void; ());
      }
      let now = Com::made(|out| {
         unsafe { *out = now[0] };
         0
      })
      .expect("the target from before");
      assert_eq!(now.raw(), target.raw());
      if let Some(path) = std::env::var_os("VELACORD_GLASS_PICTURE") {
         let bytes = glass.concat();
         image::save_buffer(path, &bytes, WINDOW[0], WINDOW[1], image::ColorType::Rgba8)
            .expect("a picture");
      }
   }

   #[test]
   fn white_text_stays_readable_over_a_white_picture() {
      let (device, context) = software_device();
      let window = make_texture(&device, &kind(0, FOR_TARGETS, 0), None).expect("a window");
      let target = make_target(&device, &window).expect("its target");
      let mut painter = Painter::new(device_of(&context).expect("a device")).expect("a painter");
      let white = vec![255; stripes().len()];
      painter
         .take_picture(&context, &Pixels {
            stamp: 9,
            size:  WINDOW,
            bytes: &white,
         })
         .expect("a white picture");
      let look = Look {
         saturation: 1.45,
         scale: 1.0,
         ..Look::default()
      };
      let pane = Pane {
         place:     [100.0, 60.0, 300.0, 280.0],
         round:     36.0,
         tint:      [0.04, 0.05, 0.08, 0.5],
         blur:      9.0,
         lens:      1.0,
         shadow:    0.3,
         fade:      40.0,
         start:     [0.0; 2],
         is_framed: false,
      };
      let texture = plain_texture(&target).expect("a plain window");
      let mut seen = |look: &Look| {
         let page = Page {
            window: 1,
            size: WINDOW,
            look,
            panes: &[pane],
         };
         painter
            .over(
               &context,
               &texture,
               &page,
               |[wide, tall]| [0.0, 0.0, wide, tall],
               &[([0, 0, 640, 400], [0, 0])],
            )
            .expect("a frame");
         read(&device, &context, &window)
      };
      let glass = seen(&look);
      let darkened = seen(&Look { dim: 0.8, ..look });
      let place = |x: usize, y: usize| y * WINDOW[0] as usize + x;
      let at = |x: usize, y: usize| glass[place(x, y)];
      assert_eq!(at(600, 200), [255; 4], "the picture itself stays as it is");
      let [inside, ..] = at(250, 250);
      assert!(inside < 90, "dark enough behind text, {inside}");
      let [top, ..] = at(600, 10);
      assert!(top < 118, "dark enough behind the window buttons, {top}");
      assert_eq!(darkened[place(600, 200)], [51, 51, 51, 255]);
      let [dark, ..] = darkened[place(250, 250)];
      assert!(dark + 20 < inside, "darker behind the glass too, {dark}");
   }

   #[test]
   fn clear_glass_lets_the_desktop_through() {
      let (device, context) = software_device();
      let window = make_texture(&device, &kind(0, FOR_TARGETS, 0), None).expect("a window");
      let target = make_target(&device, &window).expect("its target");
      let mut painter = Painter::new(device_of(&context).expect("a device")).expect("a painter");
      let look = Look {
         light: 1.0,
         scale: 1.0,
         is_clear: true,
         ..Look::default()
      };
      let pane = Pane {
         place:     [100.0, 60.0, 300.0, 280.0],
         round:     36.0,
         tint:      [0.04, 0.05, 0.08, 0.5],
         blur:      9.0,
         lens:      1.0,
         shadow:    0.3,
         fade:      40.0,
         start:     [0.0; 2],
         is_framed: false,
      };
      let page = Page {
         window: 1,
         size:   WINDOW,
         look:   &look,
         panes:  &[pane],
      };
      let whole = ([0, 0, 640, 400], [0, 0]);
      let texture = plain_texture(&target).expect("a plain window");
      painter
         .over(
            &context,
            &texture,
            &page,
            |[wide, tall]| [0.0, 0.0, wide, tall],
            &[whole],
         )
         .expect("a frame");
      let glass = read(&device, &context, &window);
      let at = |x: usize, y: usize| y * WINDOW[0] as usize + x;
      assert_eq!(
         glass[at(600, 200)],
         [0; 4],
         "far away only the desktop is left"
      );
      assert_eq!(
         glass[at(600, 20)],
         [0, 0, 0, 107],
         "behind the window buttons it is darker"
      );
      let [plain, .., inside] = glass[at(250, 250)];
      assert!(
         (120..160).contains(&inside),
         "half of the desktop shines through, {inside}"
      );
      let [red, .., below] = glass[at(250, 345)];
      assert!(
         red == 0 && (10..120).contains(&below),
         "a shadow is dark, not solid, {below}"
      );
      let [edge, .., strength] = glass[at(250, 61)];
      assert!(
         edge > plain + 50 && strength > inside,
         "a bright upper edge, {edge} over {plain}"
      );
      assert!(
         glass
            .iter()
            .all(|[red, green, blue, solid]| { red.max(green).max(blue) <= solid })
      );
      let around: Vec<_> = (0..=20_u8)
         .map(|step| {
            let turn = f32::from(step) / 20.0 * std::f32::consts::FRAC_PI_2;
            let from = |middle: f32, side: f32| side.mul_add(35.0, middle);
            #[expect(
               clippy::cast_possible_truncation,
               clippy::cast_sign_loss,
               reason = "a place"
            )]
            let [x, y] =
               [from(364.0, turn.sin()), from(304.0, turn.cos())].map(|side| side as usize);
            glass[at(x, y)][0]
         })
         .collect();
      assert!(
         around.iter().all(|light| *light > plain + 10),
         "the edge has no gap, {around:?} over {plain}"
      );
      let green = [0.0, 1.0, 0.0, 1.0_f32];
      unsafe {
         ask!(&context, CLEAR, target.raw() => *mut c_void, green.as_ptr() => *const f32; ());
      }
      painter
         .soften(&context, &target, &page, &Above::default(), &[whole])
         .expect("soft ends");
      let soft = read(&device, &context, &window);
      assert_eq!(
         soft[at(250, 290)],
         [0, 255, 0, 255],
         "above the end nothing changes"
      );
      assert_eq!(
         soft[at(250, 338)],
         glass[at(250, 338)],
         "at the end only glass is left"
      );
      assert_eq!(
         soft[at(101, 338)],
         glass[at(101, 338)],
         "nothing sticks out of the corner"
      );
      let window_above = Above {
         covers: Vec::new(),
         dim:    [0.0, 0.0, 0.0, 0.5],
      };
      painter
         .soften(&context, &target, &page, &window_above, &[whole])
         .expect("dimmed ends");
      let dimmed = read(&device, &context, &window);
      let [[red, .., solid], [was_red, .., was_solid]] =
         [&dimmed, &glass].map(|picture| picture[at(250, 338)]);
      assert!(
         red.abs_diff(was_red / 2) <= 1 && solid.abs_diff(was_solid / 2 + 127) <= 2,
         "an end is as dark as the rest behind a window, {red} {solid} from {was_red} {was_solid}"
      );
   }
}
