use std::{
   ffi::c_void,
   sync::{
      Arc,
      OnceLock,
      PoisonError,
      RwLock,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   index::Isa,
   locate::{
      folder_icon::{
         BYTES_PER_ID,
         FOLDER,
         GridOfFolder,
      },
      parts::ElementId,
   },
};

use crate::{
   arrange,
   detour::{
      Original,
      function_at,
      guarded,
   },
   gpui::{
      self,
      BareBox,
      FULL_WIDTH,
      RawElement,
      gpui_px,
   },
   located::{
      self,
      LazyMap,
   },
   server_list,
   shape::{
      ABSOLUTE,
      LEFT,
      TALL,
      TOP,
      WIDE,
      around,
      styled,
   },
};

const CLIPS_OVERFLOW: u8 = 1;

#[repr(C, align(8))]
struct Id([u8; BYTES_PER_ID]);

type Grid = unsafe extern "C" fn(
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
) -> RawElement;

static GRID: Original<Grid> = Original::new();
static FOUND: OnceLock<(GridOfFolder, ElementId)> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::FOLDER_GRID.get(ix).and_then(|grid| {
      let id = grid.check(Isa::HOST, || {
         let fade = located::SCALE_FADE.get(ix)?;
         Ok(fade.layout)
      })?;
      if !grid.takes_name {
         return Err("the folder grid is not drawn as one element".to_owned());
      }
      Ok((grid, id))
   });
   let (grid, _) = match found {
      Ok(found) => FOUND.get_or_init(|| found),
      Err(err) => {
         log::warn!("folder icons: {err}, folders keep their look");
         return;
      },
   };
   if unsafe { GRID.at_entry(image, grid.draw, on_grid, "folder icons") } {
      log::info!("folder icons: following folders at {:#x}", grid.draw);
   }
}

struct Picture {
   setter: u64,
   folder: u64,
   url:    Arc<str>,
}

static PICTURES: RwLock<Vec<Picture>> = RwLock::new(Vec::new());

fn change(work: impl FnOnce(&mut Vec<Picture>) -> bool) {
   let mut pictures = PICTURES.write().unwrap_or_else(PoisonError::into_inner);
   let has_changed = work(&mut pictures);
   drop(pictures);
   if has_changed {
      server_list::invalidate();
   }
}

pub fn set(setter: u64, folder: u64, url: &str) -> bool {
   let found = FOUND.get().filter(|_| GRID.is_hooked());
   let Some(folder) = found.and_then(|(grid, at)| key_of(grid, at, folder)) else {
      return false;
   };
   change(|pictures| {
      pictures.retain(|picture| picture.setter != setter);
      pictures.push(Picture {
         setter,
         folder,
         url: url.into(),
      });
      true
   });
   true
}

pub fn remove(setter: u64) {
   change(|pictures| forget(pictures, setter));
}

fn forget(pictures: &mut Vec<Picture>, setter: u64) -> bool {
   let of_setter = pictures.extract_if(.., |picture| picture.setter == setter);
   of_setter.count() > 0
}

fn picture_for(folder: u64) -> Option<Arc<str>> {
   PICTURES
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .rfind(|picture| picture.folder == folder)
      .map(|newest| Arc::clone(&newest.url))
}

fn key_of(grid: &GridOfFolder, at: &ElementId, folder: u64) -> Option<u64> {
   type Named = unsafe extern "C" fn(*const u8, usize, u64) -> Id;

   let Some(named) = grid.make_id else {
      return Some(folder);
   };
   let id = unsafe { function_at::<Named>(named)(FOLDER.as_ptr(), FOLDER.len(), folder) };
   let key = id.0.get(at.key..)?.first_chunk()?;
   (id.0.get(at.kind.at) == Some(&at.kind.value)).then_some(u64::from_ne_bytes(*key))
}

unsafe fn key_at(at: &ElementId, id: *const u8) -> Option<u64> {
   unsafe {
      let asks_if_folder = !id.is_null() && id.add(at.kind.at).read() == at.kind.value;
      asks_if_folder.then(|| id.add(at.key).cast::<u64>().read_unaligned())
   }
}

fn picture_of(id: *const u8) -> Option<Arc<str>> {
   let (_, at) = FOUND.get()?;
   picture_for(unsafe { key_at(at, id) }?)
}

struct Cover {
   whole:   BareBox,
   picture: RawElement,
}

impl Cover {
   fn new(url: &str, slide: f32) -> Option<Self> {
      let picture = gpui::image_over(url, 1.0, [FULL_WIDTH; 2], arrange::folder_corners())?;
      let moved = styled(gpui::bare_box()?, |s| {
         s.set(s.at.position, ABSOLUTE);
         s.length(s.at.inset[TOP], gpui_px(slide.round()));
         s.length(s.at.inset[LEFT], gpui_px(0.0));
         s.length(s.at.size[WIDE], FULL_WIDTH);
         s.length(s.at.size[TALL], FULL_WIDTH);
      });
      Some(Self {
         whole:   styled(gpui::bare_box()?, |s| {
            s.float(s.at.flex.shrink, 0.0);
            s.set(s.at.overflow.x, CLIPS_OVERFLOW);
            s.set(s.at.overflow.y, CLIPS_OVERFLOW);
         }),
         picture: around(moved, picture).and_then(gpui::box_as_any)?,
      })
   }

   fn over(mut self, mut folder: RawElement) -> RawElement {
      if !gpui::append_any(&mut self.whole, &mut folder) {
         return folder;
      }
      gpui::append_any(&mut self.whole, &mut self.picture);
      gpui::box_as_any(self.whole).unwrap_or(folder)
   }
}

unsafe extern "C" fn on_grid(
   id: *const u8,
   color: *const u8,
   servers: *const usize,
   count: usize,
   badge: *const u8,
   slide: f32,
   a6: usize,
   a7: usize,
   name: *const u8,
   name_span: usize,
   app: *mut c_void,
) -> RawElement {
   let cover = guarded(|| {
      let url = picture_of(id)?;
      gpui::inside_app(app, || Cover::new(&url, slide))
   })
   .flatten();
   let count = if cover.is_some() { 0 } else { count };
   let folder = unsafe {
      GRID.function()(
         id, color, servers, count, badge, slide, a6, a7, name, name_span, app,
      )
   };
   match cover {
      Some(cover) => cover.over(folder),
      None => folder,
   }
}

#[cfg(test)]
mod tests {
   use std::{
      mem::MaybeUninit,
      ptr,
   };

   use phoenix_sigs::{
      layout::ELEMENT_SPACE,
      locate::parts::Tag,
   };

   use super::*;
   use crate::detour::address_of;

   const AT: ElementId = ElementId {
      kind: Tag { at: 1, value: 7 },
      key:  8,
   };

   fn grid(folder_id: Option<usize>) -> GridOfFolder {
      GridOfFolder {
         draw:       0,
         arity:      None,
         make_id:    folder_id,
         id:         None,
         takes_name: true,
      }
   }

   unsafe extern "C" fn named(name: *const u8, len: usize, folder: u64) -> Id {
      let name = unsafe { std::slice::from_raw_parts(name, len) };
      let mut id = Id([0; BYTES_PER_ID]);
      id.0[1] = if name == FOLDER && folder != 9 { 7 } else { 0 };
      id.0[8..16].copy_from_slice(&(folder + 1).to_ne_bytes());
      id
   }

   #[test]
   fn a_folder_is_known_by_the_key_of_its_id() {
      assert_eq!(key_of(&grid(None), &AT, 5), Some(5));
      let named = grid(Some(address_of(
         named as unsafe extern "C" fn(*const u8, usize, u64) -> Id,
      )));
      assert_eq!(key_of(&named, &AT, 5), Some(6));
      assert_eq!(key_of(&named, &AT, 9), None);
      let mut id = Id([0; BYTES_PER_ID]);
      id.0[8..16].copy_from_slice(&77_u64.to_ne_bytes());
      assert_eq!(unsafe { key_at(&AT, id.0.as_ptr()) }, None);
      id.0[1] = 7;
      assert_eq!(unsafe { key_at(&AT, id.0.as_ptr()) }, Some(77));
      assert_eq!(unsafe { key_at(&AT, std::ptr::null()) }, None);
   }

   #[test]
   fn the_grid_hands_back_one_element() {
      const PASSED: usize = 11;

      unsafe extern "C" fn drawn(
         _: *const u8,
         _: *const u8,
         _: *const usize,
         count: usize,
         _: *const u8,
         slide: f32,
         _: usize,
         _: usize,
         _: *const u8,
         name_span: usize,
         app: *mut c_void,
      ) -> RawElement {
         assert_eq!((count, name_span, app.addr()), (3, 4, PASSED));
         assert!((slide - 2.5).abs() < f32::EPSILON);
         RawElement([9; ELEMENT_SPACE])
      }

      #[repr(C)]
      struct Caller {
         drawn: MaybeUninit<RawElement>,
         kept:  [u8; 512],
      }

      GRID.stand_in(drawn);
      let mut caller = Caller {
         drawn: MaybeUninit::uninit(),
         kept:  [5; 512],
      };
      caller.drawn.write(unsafe {
         on_grid(
            ptr::null(),
            ptr::null(),
            ptr::null(),
            3,
            ptr::null(),
            2.5,
            0,
            0,
            ptr::null(),
            4,
            ptr::without_provenance_mut(PASSED),
         )
      });
      assert_eq!(
         unsafe { caller.drawn.assume_init_ref() }.0,
         [9; ELEMENT_SPACE]
      );
      assert_eq!(caller.kept, [5; 512]);
   }

   #[test]
   fn the_newest_picture_of_a_folder_is_shown() {
      let picture = |setter, folder, url: &str| {
         Picture {
            setter,
            folder,
            url: url.into(),
         }
      };
      let shown = || picture_for(1 << 50);
      change(|pictures| {
         pictures.extend([
            picture(1, 1 << 50, "first"),
            picture(2, 1 << 50, "second"),
            picture(3, 1 << 51, "of another folder"),
         ]);
         assert!(!forget(pictures, 4));
         false
      });
      assert_eq!(shown().as_deref(), Some("second"));
      remove(2);
      assert_eq!(shown().as_deref(), Some("first"));
      change(|pictures| {
         assert!(forget(pictures, 1));
         false
      });
      assert_eq!(shown(), None);
   }
}
