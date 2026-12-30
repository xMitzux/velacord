use std::io::Cursor;

use image::{
   DynamicImage,
   ImageReader,
   Limits,
   Rgb,
   RgbImage,
   codecs::jpeg::JpegEncoder,
};

const MOST_SIDE: u32 = 4096;
const MOST_MEMORY: u64 = 48 << 20;
const MOST_TO_SEND: usize = 190_000;
const TRIES: [(u32, u32, u8); 5] = [
   (1280, 720, 85),
   (1280, 720, 65),
   (960, 540, 65),
   (640, 360, 65),
   (480, 270, 40),
];

fn decode(bytes: &[u8]) -> Result<DynamicImage, String> {
   let mut limits = Limits::default();
   limits.max_image_width = Some(MOST_SIDE);
   limits.max_image_height = Some(MOST_SIDE);
   limits.max_alloc = Some(MOST_MEMORY);
   let mut reader = ImageReader::new(Cursor::new(bytes))
      .with_guessed_format()
      .map_err(|err| err.to_string())?;
   reader.limits(limits);
   reader.decode().map_err(|err| err.to_string())
}

fn on_black(picture: &DynamicImage) -> RgbImage {
   if !picture.color().has_alpha() {
      return picture.to_rgb8();
   }
   let seen = picture.to_rgba8();
   RgbImage::from_fn(seen.width(), seen.height(), |x, y| {
      let [red, green, blue, strength] = seen.get_pixel(x, y).0;
      let dim = |part: u8| (u16::from(part) * u16::from(strength) / 255) as u8;
      Rgb([dim(red), dim(green), dim(blue)])
   })
}

pub fn small(bytes: &[u8]) -> Result<Vec<u8>, String> {
   let picture = decode(bytes)?;
   for (most_wide, most_tall, quality) in TRIES {
      let sized = if picture.width() <= most_wide && picture.height() <= most_tall {
         on_black(&picture)
      } else {
         on_black(&picture.thumbnail(most_wide, most_tall))
      };
      let mut ready = Vec::new();
      JpegEncoder::new_with_quality(&mut ready, quality)
         .encode_image(&sized)
         .map_err(|err| err.to_string())?;
      if ready.len() <= MOST_TO_SEND {
         return Ok(ready);
      }
   }
   Err("it stays too big".to_owned())
}

#[cfg(test)]
mod tests {
   use image::{
      ImageFormat,
      Rgba,
      RgbaImage,
   };

   use super::*;

   fn png(sides: [u32; 2], pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
      let picture = RgbaImage::from_fn(sides[0], sides[1], |x, y| Rgba(pixel(x, y)));
      let mut bytes = Cursor::new(Vec::new());
      picture.write_to(&mut bytes, ImageFormat::Png).unwrap();
      bytes.into_inner()
   }

   #[test]
   fn even_noise_gets_small_enough_for_discord() {
      let noise = png([1920, 1080], |x, y| {
         let mixed = x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503).rotate_left(x % 31);
         let [red, green, blue, _] = mixed.wrapping_mul(1_597_334_677).to_le_bytes();
         [red, green, blue, 255]
      });
      let ready = small(&noise).unwrap();
      assert!(ready.len() <= MOST_TO_SEND, "{}", ready.len());
      assert!(ready.starts_with(&[0xFF, 0xD8, 0xFF]));
   }

   #[test]
   fn a_picture_keeps_its_shape_and_never_grows() {
      let sides = |width, height| {
         let ready = small(&png([width, height], |_, _| [90, 90, 200, 255])).unwrap();
         let picture = decode(&ready).unwrap();
         [picture.width(), picture.height()]
      };
      assert_eq!(sides(2560, 1440), [1280, 720]);
      assert_eq!(sides(1000, 2000), [360, 720]);
      assert_eq!(sides(4000, 3), [1280, 1]);
      assert_eq!(sides(200, 100), [200, 100]);
   }

   #[test]
   fn see_through_parts_become_black() {
      let ready = small(&png([64, 64], |_, _| [255, 255, 255, 0])).unwrap();
      let middle = decode(&ready).unwrap().to_rgb8().get_pixel(32, 32).0;
      assert!(middle.iter().all(|part| *part < 8), "{middle:?}");
   }

   #[test]
   fn other_files_and_huge_pictures_are_refused() {
      for bytes in [
         &b"<!DOCTYPE html>"[..],
         b"GIF89a",
         b"\x89PNG\r\n\x1a\n",
         b"\xFF\xD8\xFF",
         b"",
      ] {
         assert!(small(bytes).is_err());
      }
      assert!(small(&png([MOST_SIDE + 1, 2], |_, _| [0; 4])).is_err());
   }
}
