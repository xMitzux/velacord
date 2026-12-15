use std::{
   ffi::c_void,
   panic::{
      self,
      AssertUnwindSafe,
   },
   sync::{
      Arc,
      OnceLock,
      PoisonError,
      RwLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   index::Isa,
   locate::folder_icon::{
      FIELDS,
      FOLDER,
      ID_BYTES,
      IdLayout,
      LAYER_BYTES,
      MASK_SIZES,
      SOURCE_BYTES,
   },
};

use crate::server_list;

const TILE: u16 = 48;

#[repr(C, align(8))]
struct Mask<const N: usize>([u8; N]);

#[repr(C, align(8))]
struct Source([u8; SOURCE_BYTES]);

#[repr(C, align(8))]
struct Layer {
   source: Source,
   fields: [u8; LAYER_BYTES - SOURCE_BYTES],
}

#[repr(C, align(8))]
struct Id([u8; ID_BYTES]);

const _: () = assert!(
   size_of::<Mask<{ MASK_SIZES[0] }>>() == MASK_SIZES[0]
      && size_of::<Mask<{ MASK_SIZES[1] }>>() == MASK_SIZES[1]
      && size_of::<Source>() == SOURCE_BYTES
      && size_of::<Layer>() == LAYER_BYTES
      && size_of::<Id>() == ID_BYTES
);

type GridFn<const N: usize> = unsafe extern "C" fn(
   *const u8,
   *const u8,
   *const usize,
   usize,
   *const u8,
   f32,
   usize,
   usize,
   *mut c_void,
) -> Mask<N>;
type NamedGridFn<const N: usize> = unsafe extern "C" fn(
   *const u8,
   *const u8,
   *const usize,
   usize,
   *const u8,
   f32,
   usize,
   usize,
   *const u8,
   usize,
   *mut c_void,
) -> Mask<N>;
type LayerFn<const N: usize> = unsafe extern "C" fn(*mut Mask<N>, *mut Layer) -> Mask<N>;
type SourceFn = unsafe extern "C" fn(*const u8, usize) -> Source;
type FolderIdFn = unsafe extern "C" fn(*const u8, usize, u64) -> Id;

static ICONS: RwLock<Vec<(u64, u64, Arc<str>)>> = RwLock::new(Vec::new());
static ANY: AtomicBool = AtomicBool::new(false);
static HOOKED: OnceLock<Hooked> = OnceLock::new();

struct Hooked {
   original:  usize,
   layer:     usize,
   source:    SourceFn,
   folder_id: Option<FolderIdFn>,
   id:        IdLayout,
   image:     u16,
   gap:       usize,
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = crate::located::FOLDER_GRID.get(ix).and_then(|found| {
      let id = found.check(Isa::HOST, || Ok(crate::located::SCALE_FADE.get(ix)?.layout))?;
      Ok((found, id))
   });
   let (found, id) = match found {
      Ok(found) => found,
      Err(err) => {
         log::warn!("folder icons: {err}, no folder pictures");
         return;
      },
   };
   let size = MASK_SIZES.iter().position(|&size| size == found.mask_size);
   let detour = match (size, found.takes_name) {
      (Some(0), false) => grid::<{ MASK_SIZES[0] }> as *const () as usize,
      (Some(1), false) => grid::<{ MASK_SIZES[1] }> as *const () as usize,
      (Some(0), true) => grid_named::<{ MASK_SIZES[0] }> as *const () as usize,
      (Some(1), true) => grid_named::<{ MASK_SIZES[1] }> as *const () as usize,
      _ => {
         log::warn!(
            "folder icons: no buffer for a {:#x} byte mask",
            found.mask_size
         );
         return;
      },
   };
   let (source, folder_id) = unsafe {
      (
         std::mem::transmute::<usize, SourceFn>(found.source),
         found
            .folder_id
            .map(|folder_id| std::mem::transmute::<usize, FolderIdFn>(folder_id)),
      )
   };
   let Some(original) =
      (unsafe { crate::hook::<usize>(image, found.grid, detour, "folder icons") })
   else {
      return;
   };
   let _ = HOOKED.set(Hooked {
      original,
      layer: found.layer,
      source,
      folder_id,
      id,
      image: found.layout.image,
      gap: found.layout.fields - SOURCE_BYTES,
   });
   log::info!("folder icons: hooked the folder grid @ {:#x}", found.grid);
}

pub fn set(id: u64, folder: u64, url: &str) -> bool {
   let Some(key) = HOOKED.get().and_then(|hooked| hooked.key(folder)) else {
      return false;
   };
   let mut icons = ICONS.write().unwrap_or_else(PoisonError::into_inner);
   icons.retain(|&(held, ..)| held != id);
   icons.push((id, key, url.into()));
   ANY.store(true, Ordering::Release);
   drop(icons);
   server_list::invalidate();
   true
}

pub fn remove(id: u64) {
   let mut icons = ICONS.write().unwrap_or_else(PoisonError::into_inner);
   let before = icons.len();
   icons.retain(|&(held, ..)| held != id);
   if icons.len() != before {
      ANY.store(!icons.is_empty(), Ordering::Release);
      drop(icons);
      server_list::invalidate();
   }
}

impl Hooked {
   fn key(&self, folder: u64) -> Option<u64> {
      let Some(folder_id) = self.folder_id else {
         return Some(folder);
      };
      let id = unsafe { folder_id(FOLDER.as_ptr(), FOLDER.len(), folder) };
      let at = &self.id;
      if *id.0.get(at.tag_at)? != at.tag {
         return None;
      }
      let key = id.0.get(at.key_at..at.key_at + 8)?;
      Some(u64::from_ne_bytes(key.try_into().ok()?))
   }

   fn picked(&self, id: *const u8, slide: f32) -> Option<(Arc<str>, Layer)> {
      let at = &self.id;
      if unsafe { id.add(at.tag_at).read() } != at.tag {
         return None;
      }
      let key = unsafe { id.add(at.key_at).cast::<u64>().read_unaligned() };
      let url = ICONS
         .read()
         .unwrap_or_else(PoisonError::into_inner)
         .iter()
         .rev()
         .find(|&&(_, held, _)| held == key)
         .map(|(.., url)| Arc::clone(url))?;
      Some((url, layer(self.image, self.gap, slide)))
   }
}

fn layer(image: u16, gap: usize, slide: f32) -> Layer {
   #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "saturates at 0 and u16::MAX like the grid's own rounding"
   )]
   let slide = slide.round() as u16;
   let mut layer = Layer {
      source: Source([0; SOURCE_BYTES]),
      fields: [0; LAYER_BYTES - SOURCE_BYTES],
   };
   let fields: [u16; FIELDS] = [image, 0, 0, 0, 0, 0, slide, TILE, TILE];
   let after = layer.fields.get_mut(gap..).unwrap_or_default();
   for (into, field) in after.as_chunks_mut().0.iter_mut().zip(fields) {
      *into = field.to_ne_bytes();
   }
   layer
}

unsafe extern "C" fn grid<const N: usize>(
   id: *const u8,
   color: *const u8,
   guilds: *const usize,
   count: usize,
   badge: *const u8,
   slide: f32,
   a5: usize,
   a6: usize,
   cx: *mut c_void,
) -> Mask<N> {
   let hooked = HOOKED.wait();
   let original = unsafe { std::mem::transmute::<usize, GridFn<N>>(hooked.original) };
   draw(hooked, id, slide, count, |count| {
      unsafe { original(id, color, guilds, count, badge, slide, a5, a6, cx) }
   })
}

unsafe extern "C" fn grid_named<const N: usize>(
   id: *const u8,
   color: *const u8,
   guilds: *const usize,
   count: usize,
   badge: *const u8,
   slide: f32,
   a5: usize,
   a6: usize,
   name: *const u8,
   name_len: usize,
   cx: *mut c_void,
) -> Mask<N> {
   let hooked = HOOKED.wait();
   let original = unsafe { std::mem::transmute::<usize, NamedGridFn<N>>(hooked.original) };
   draw(hooked, id, slide, count, |count| {
      unsafe {
         original(
            id, color, guilds, count, badge, slide, a5, a6, name, name_len, cx,
         )
      }
   })
}

fn draw<const N: usize>(
   hooked: &Hooked,
   id: *const u8,
   slide: f32,
   count: usize,
   original: impl Fn(usize) -> Mask<N>,
) -> Mask<N> {
   let push = unsafe { std::mem::transmute::<usize, LayerFn<N>>(hooked.layer) };
   let picked = if ANY.load(Ordering::Acquire) && !id.is_null() {
      panic::catch_unwind(AssertUnwindSafe(|| hooked.picked(id, slide)))
         .ok()
         .flatten()
   } else {
      None
   };
   let Some((url, mut layer)) = picked else {
      return original(count);
   };
   let mut mask = original(0);
   layer.source = unsafe { (hooked.source)(url.as_ptr(), url.len()) };
   unsafe { push(&raw mut mask, &raw mut layer) }
}
