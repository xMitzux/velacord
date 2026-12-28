use std::{
   io::Cursor,
   path::Path,
   sync::{
      Arc,
      Mutex,
      OnceLock,
      PoisonError,
   },
};

use image::{
   ImageFormat,
   imageops::FilterType,
};
use phoenix_hook::image::Image;

use crate::picture;

type DecodeFn =
   unsafe extern "C" fn(*mut [usize; 3], *const u8, usize, u32, u32) -> *mut [usize; 3];

const WIDE: u32 = 1280;
const TALL: u32 = 720;
const UNREADABLE: usize = usize::MAX;

static ORIGINAL: OnceLock<DecodeFn> = OnceLock::new();
static PICTURE: Mutex<Option<Arc<[u8]>>> = Mutex::new(None);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let target = match crate::located::CAMERA_PICTURE.get(ix) {
      Ok(target) => target,
      Err(err) => return log::warn!("camera background: {err}"),
   };
   let hooked = unsafe {
      crate::hook_sret::<DecodeFn>(
         image,
         target,
         decode as *const () as usize,
         "camera background",
      )
   };
   if let Some(original) = hooked {
      let _ = ORIGINAL.set(original);
   }
}

pub fn ready() -> bool {
   ORIGINAL.get().is_some()
}

pub fn show(file: Option<&Path>) -> Result<(), String> {
   let next = file.map(prepared).transpose()?;
   *PICTURE.lock().unwrap_or_else(PoisonError::into_inner) = next;
   Ok(())
}

fn prepared(file: &Path) -> Result<Arc<[u8]>, String> {
   let picture = picture::read(file)?.resize_to_fill(WIDE, TALL, FilterType::CatmullRom);
   let mut bytes = Cursor::new(Vec::new());
   picture
      .to_rgba8()
      .write_to(&mut bytes, ImageFormat::Png)
      .map_err(|err| err.to_string())?;
   Ok(bytes.into_inner().into())
}

extern "C" fn decode(
   out: *mut [usize; 3],
   bytes: *const u8,
   len: usize,
   wide: u32,
   tall: u32,
) -> *mut [usize; 3] {
   let original = ORIGINAL.wait();
   let own = PICTURE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone();
   if let Some(own) = own {
      let done = unsafe { original(out, own.as_ptr(), own.len(), wide, tall) };
      if unsafe { (*out)[0] } != UNREADABLE {
         log::info!("camera background: own picture used");
         return done;
      }
   }
   unsafe { original(out, bytes, len, wide, tall) }
}

#[cfg(test)]
mod tests {
   use image::{
      DynamicImage,
      GenericImageView,
   };

   #[test]
   fn a_picture_of_any_shape_fills_the_camera() {
      let dir = std::env::temp_dir().join(format!("velacord-camera-{}", std::process::id()));
      std::fs::create_dir_all(&dir).expect("folder");
      for (wide, tall) in [(300, 900), (2000, 500), (1280, 720)] {
         let file = dir.join(format!("{wide}x{tall}.png"));
         DynamicImage::new_rgb8(wide, tall)
            .save(&file)
            .expect("picture");
         let bytes = super::prepared(&file).expect("prepared");
         let made = image::load_from_memory(&bytes).expect("a picture again");
         assert_eq!(made.dimensions(), (super::WIDE, super::TALL));
      }
      let text = dir.join("text.png");
      std::fs::write(&text, b"no picture").expect("file");
      assert!(super::prepared(&text).is_err());
      std::fs::remove_dir_all(dir).expect("cleaned up");
   }
}
