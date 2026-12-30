use std::{
   borrow::Cow,
   collections::BTreeSet,
   hash::{
      DefaultHasher,
      Hash,
      Hasher,
   },
   ptr,
};

use phoenix_sigs::locate::favorite_media::{
   FavoriteMedia,
   GIF_SPACE,
   ShapeOfGif,
};

use crate::{
   detour::function_at,
   gpui::Scratch,
   host::{
      Heap,
      Parts,
      words_at,
   },
};

type CopyTextCall =
   unsafe extern "C" fn(copy: *mut Parts, text: *const u8, len: usize) -> *mut Parts;

pub const NONE: usize = usize::MAX;

pub struct Promoted(BTreeSet<u64>);

impl Promoted {
   const MOST: usize = 4096;

   pub const fn none() -> Self {
      Self(BTreeSet::new())
   }

   pub fn add(&mut self, url: &str) {
      if self.0.len() >= Self::MOST && !self.has(url) {
         self.0.clear();
      }
      self.0.insert(short(url));
   }

   pub fn has(&self, url: &str) -> bool {
      self.0.contains(&short(url))
   }
}

pub fn short(url: &str) -> u64 {
   let mut hasher = DefaultHasher::new();
   url.hash(&mut hasher);
   hasher.finish()
}

pub fn is_still(url: &[u8]) -> bool {
   const ENDINGS: [&str; 10] = [
      "bmp", "heic", "heif", "jfif", "jpeg", "jpg", "png", "tif", "tiff", "webp",
   ];

   let path = url.split(|byte| b"?#".contains(byte)).next();
   let mut parts = path.unwrap_or_default().rsplit(|&byte| byte == b'.');
   let (Some(ending), Some(_)) = (parts.next(), parts.next()) else {
      return false;
   };
   ENDINGS
      .iter()
      .any(|still| ending.eq_ignore_ascii_case(still.as_bytes()))
}

pub unsafe fn http_text<'a>(field: *const u8) -> Option<&'a str> {
   const LONGEST: usize = 64 * 1024;

   let held = unsafe { Parts::at(field) };
   if held.len > held.cap.min(LONGEST) {
      return None;
   }
   let text = unsafe { words_at(held.start(), held.len) }?;
   let is_link = text.starts_with("https://") || text.starts_with("http://");
   is_link.then_some(text)
}

const unsafe fn number(field: *const u8) -> u32 {
   unsafe { field.cast::<u32>().read_unaligned() }
}

pub unsafe fn size_at(field: *const u8) -> Option<u32> {
   const IS_KNOWN: u32 = 1;

   let [state, size] = unsafe { field.cast::<[u32; 2]>().read_unaligned() };
   (state == IS_KNOWN && size > 0).then_some(size)
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "the size is between 1 and 16384"
)]
pub const fn pixels(size: f32) -> u32 {
   size.clamp(1.0, 16384.0).round() as u32
}

pub struct Favorite<'a> {
   link:     Cow<'a, str>,
   src:      Cow<'a, str>,
   size:     [u32; 2],
   is_video: bool,
}

impl<'a> Favorite<'a> {
   pub fn of(src: &'a str, size: [u32; 2], is_video: bool) -> Self {
      let link = src
         .strip_prefix("https://media.discordapp.net/attachments/")
         .map_or(Cow::Borrowed(src), |attachment| {
            Cow::Owned(format!(
               "https://cdn.discordapp.com/attachments/{attachment}"
            ))
         });
      Self {
         link,
         src: Cow::Borrowed(src),
         size,
         is_video,
      }
   }

   pub unsafe fn read(place: *const u8, layout: &ShapeOfGif) -> Option<Self> {
      let favorite = unsafe {
         Self {
            link:     Cow::Borrowed(http_text(place.add(layout.url))?),
            src:      Cow::Borrowed(http_text(place.add(layout.src))?),
            size:     layout.size.map(|field| number(place.add(field))),
            is_video: place.add(layout.video).read() != 0,
         }
      };
      Some(favorite)
   }

   pub fn as_video(self) -> Favorite<'static> {
      Favorite {
         link:     Cow::Owned(self.link.into_owned()),
         src:      Cow::Owned(self.src.into_owned()),
         size:     self.size,
         is_video: true,
      }
   }

   pub fn src(&self) -> &str {
      &self.src
   }

   fn texts(&self, layout: &ShapeOfGif) -> impl Iterator<Item = (usize, &str)> {
      let fields = [
         (Some(layout.url), &self.link),
         (Some(layout.src), &self.src),
         (layout.gif_src, &self.src),
      ];
      fields
         .into_iter()
         .filter_map(|(field, text)| Some((field?, text.as_ref())))
   }

   unsafe fn fill(
      &self,
      place: *mut u8,
      layout: &ShapeOfGif,
      texts: impl IntoIterator<Item = (usize, Parts)>,
   ) {
      unsafe {
         for (field, text) in texts {
            text.write(place.add(field));
         }
         for (field, size) in layout.size.into_iter().zip(self.size) {
            place.add(field).cast::<u32>().write_unaligned(size);
         }
         place.add(layout.video).write(self.is_video.into());
      }
   }

   pub fn lent(&self, layout: &ShapeOfGif) -> Scratch<GIF_SPACE> {
      let lend = |(field, text): (usize, &str)| {
         let parts = Parts {
            cap: text.len(),
            ptr: text.as_ptr().expose_provenance(),
            len: text.len(),
         };
         (field, parts)
      };
      let mut room = Scratch::zeroed();
      unsafe { self.fill(room.as_mut_ptr(), layout, self.texts(layout).map(lend)) };
      room
   }

   pub unsafe fn put(&self, place: *mut u8, found: &FavoriteMedia) {
      let copies = self
         .texts(&found.gif)
         .map(|(field, text)| Some((field, unsafe { copied(text, found.copy_text) }?)));
      if let Some(copies) = copies.collect::<Option<Vec<_>>>() {
         unsafe {
            ptr::write_bytes(place, 0, found.gif.bytes);
            self.fill(place, &found.gif, copies);
         }
      }
   }
}

unsafe fn copied(text: &str, copy: Option<usize>) -> Option<Parts> {
   let Some(copy) = copy else {
      return Heap::discord()?.text(text);
   };
   let mut copied = Parts::empty(1);
   unsafe { function_at::<CopyTextCall>(copy)(&raw mut copied, text.as_ptr(), text.len()) };
   Some(copied)
}

#[cfg(test)]
mod tests {
   use super::*;

   const LAYOUT: ShapeOfGif = ShapeOfGif {
      bytes:   88,
      url:     0,
      src:     24,
      gif_src: Some(64),
      size:    [48, 52],
      video:   56,
   };

   #[test]
   fn only_pictures_that_stand_still_count() {
      let is_still = |path: &str| {
         super::is_still(format!("https://cdn.discordapp.com/attachments/1/2/{path}").as_bytes())
      };
      assert!(is_still("c.PNG?ex=1&hm=2"));
      assert!(is_still("photo.jpeg"));
      assert!(is_still("two.dots.webp#here"));
      assert!(!is_still("c.gif?x=.png"));
      assert!(!is_still("c.gif#.png"));
      assert!(!is_still("clip.mp4"));
      assert!(!is_still("noext"));
      assert!(!super::is_still(b"png"));
      assert!(!super::is_still(b""));
   }

   #[test]
   fn an_attachment_is_kept_with_its_lasting_link() {
      let link = |src| Favorite::of(src, [1, 1], true).link;
      assert_eq!(
         link("https://media.discordapp.net/attachments/1/2/a.mp4?ex=1"),
         "https://cdn.discordapp.com/attachments/1/2/a.mp4?ex=1"
      );
      let elsewhere = "https://images-ext-1.discordapp.net/external/x/a.png";
      assert_eq!(link(elsewhere), elsewhere);
   }

   #[test]
   fn a_lent_favorite_reads_the_same() {
      let src = "https://media.discordapp.net/attachments/1/2/a.png";
      let favorite = Favorite::of(src, [640, 480], true);
      let lent = favorite.lent(&LAYOUT);
      let read = unsafe { Favorite::read(lent.as_ptr(), &LAYOUT) }.unwrap();
      assert_eq!((&read.link, read.src()), (&favorite.link, src));
      assert_eq!((read.size, read.is_video), ([640, 480], true));
      assert_eq!(unsafe { http_text(lent.as_ptr().add(64)) }, Some(src));
   }

   #[test]
   fn a_favorite_becomes_a_video() {
      let picture = Favorite::of("https://a/b.png", [1, 2], false);
      let lent = picture.lent(&LAYOUT);
      assert!(
         !unsafe { Favorite::read(lent.as_ptr(), &LAYOUT) }
            .unwrap()
            .is_video
      );
      let video = picture.as_video();
      assert!(video.is_video);
      assert_eq!((video.src(), video.size), ("https://a/b.png", [1, 2]));
   }

   #[test]
   fn only_whole_links_are_read() {
      let read = |text: &'static str, cap: usize, len: usize| {
         let parts = Parts {
            cap,
            ptr: text.as_ptr().expose_provenance(),
            len,
         };
         unsafe { http_text((&raw const parts).cast()) }
      };
      assert_eq!(read("http://a", 8, 8), Some("http://a"));
      assert_eq!(read("http://a", 7, 8), None);
      assert_eq!(read("file://a", 8, 8), None);
      assert_eq!(read("http://a", 0, 0), None);
   }

   #[test]
   fn a_size_must_be_known() {
      let size = |state: u32, size: u32| unsafe { size_at([state, size].as_ptr().cast()) };
      assert_eq!(size(1, 640), Some(640));
      assert_eq!(size(1, 0), None);
      assert_eq!(size(0, 640), None);
      assert_eq!([0.0, 1.4, 1.5, 90_000.0].map(pixels), [1, 1, 2, 16384]);
   }

   #[test]
   fn a_full_memory_starts_over_only_for_something_new() {
      let mut promoted = Promoted::none();
      for number in 0..Promoted::MOST {
         promoted.add(&number.to_string());
      }
      promoted.add("7");
      assert_eq!(promoted.0.len(), Promoted::MOST);
      assert!(promoted.has("0"));
      promoted.add("new");
      assert!(promoted.has("new") && !promoted.has("0"));
      assert_eq!(promoted.0.len(), 1);
   }
}
