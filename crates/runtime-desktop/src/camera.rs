use std::{
   io::Cursor,
   path::Path,
   sync::{
      Arc,
      Mutex,
   },
};

use image::{
   ImageFormat,
   imageops::FilterType,
};
use phoenix_hook::image::Image;

use crate::{
   detour::Original,
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
   picture,
   switches::locked,
};

type DecodeCall =
   unsafe extern "C" fn(*mut [usize; 3], *const u8, usize, u32, u32) -> *mut [usize; 3];

const WIDE: u32 = 1280;
const TALL: u32 = 720;
const UNREADABLE: usize = usize::MAX;

static ORIGINAL: Original<DecodeCall> = Original::new();
static PICTURE: Mutex<Option<Arc<[u8]>>> = Mutex::new(None);

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   const WHAT: &str = "camera background";
   if let Some(target) = located::CAMERA_PICTURE.get(ix).or_warn(WHAT, "") {
      unsafe { ORIGINAL.at_builder(image, target, decode, WHAT) };
   }
}

pub fn ready() -> bool {
   ORIGINAL.is_hooked()
}

pub fn show(file: Option<&Path>) -> Result<(), String> {
   let next = file.map(prepared).transpose()?;
   *locked(&PICTURE) = next;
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
   let original = ORIGINAL.function();
   let own = locked(&PICTURE).clone();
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
