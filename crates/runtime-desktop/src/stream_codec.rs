use std::{
   ffi::c_void,
   panic::AssertUnwindSafe,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::VideoCodec;
use phoenix_sigs::locate::stream_codec::{
   CodecWriter,
   codec_writer,
};

use crate::discord::VecParts;

type WriteFn = unsafe extern "C" fn(*mut c_void, *const u8) -> *mut c_void;

const MOST_WORDS: usize = 32;
const MOST_NAME: usize = 32;
const FIRST: u32 = 10;
const SECOND: u32 = 20;
const VIDEO: &[u8] = b"video";
const CAN_SEND: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wanted {
   pub first:  VideoCodec,
   pub second: Option<VideoCodec>,
}

impl Wanted {
   fn rank(self, name: &[u8]) -> Option<u32> {
      if name == self.first.name().as_bytes() {
         return Some(FIRST);
      }
      self
         .second
         .is_some_and(|second| name == second.name().as_bytes())
         .then_some(SECOND)
   }
}

static WANTED: Mutex<Option<Wanted>> = Mutex::new(None);
static WRITER: OnceLock<(WriteFn, CodecWriter)> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found = match crate::located::get("stream_codec::codec_writer", || codec_writer(ix)) {
      Ok(found) => found,
      Err(err) => return log::warn!("stream codec: {err}"),
   };
   if found.size > MOST_WORDS * size_of::<u64>() {
      return log::warn!(
         "stream codec: {} bytes a codec is more than expected",
         found.size
      );
   }
   let hooked = unsafe {
      crate::hook_sret::<WriteFn>(
         image,
         found.write,
         write_detour as *const () as usize,
         "stream codec",
      )
   };
   if let Some(original) = hooked
      && WRITER.set((original, found)).is_ok()
   {
      log::info!("stream codec: hooked the codec writer @ {:#x}", found.write);
   }
}

pub fn ready() -> bool {
   WRITER.get().is_some()
}

pub fn set(wanted: Option<Wanted>) {
   let mut held = WANTED.lock().unwrap_or_else(PoisonError::into_inner);
   if *held == wanted {
      return;
   }
   *held = wanted;
   match wanted {
      Some(wanted) => {
         log::info!(
            "stream codec: {} first, then {}",
            wanted.first.name(),
            wanted.second.map_or("Discord's choice", VideoCodec::name)
         );
      },
      None => log::info!("stream codec: Discord's choice"),
   }
}

unsafe extern "C" fn write_detour(out: *mut c_void, codec: *const u8) -> *mut c_void {
   let (original, at) = WRITER.wait();
   let changed = std::panic::catch_unwind(AssertUnwindSafe(|| {
      let wanted = (*WANTED.lock().unwrap_or_else(PoisonError::into_inner))?;
      unsafe { ranked(at, codec, wanted) }
   }))
   .ok()
   .flatten();
   changed.map_or_else(
      || unsafe { original(out, codec) },
      |copy| unsafe { original(out, copy.as_ptr().cast()) },
   )
}

unsafe fn ranked(at: &CodecWriter, codec: *const u8, wanted: Wanted) -> Option<[u64; MOST_WORDS]> {
   if codec.is_null() || unsafe { text(codec, at.kind) }? != VIDEO {
      return None;
   }
   let name = unsafe { text(codec, at.name) }?;
   let rank = wanted.rank(name)?;
   if unsafe { *codec.add(at.encode) } != CAN_SEND {
      log::info!(
         "stream codec: this computer can't send {}",
         String::from_utf8_lossy(name)
      );
      return None;
   }
   let mut copy = [0_u64; MOST_WORDS];
   unsafe {
      let bytes = copy.as_mut_ptr().cast::<u8>();
      std::ptr::copy_nonoverlapping(codec, bytes, at.size);
      bytes.add(at.priority).cast::<u32>().write_unaligned(rank);
   }
   log::info!(
      "stream codec: offering {} as number {rank}",
      String::from_utf8_lossy(name)
   );
   Some(copy)
}

unsafe fn text<'a>(codec: *const u8, offset: usize) -> Option<&'a [u8]> {
   let text = unsafe { codec.add(offset).cast::<VecParts>().read_unaligned() };
   if text.ptr.is_null() || text.len > MOST_NAME {
      return None;
   }
   Some(unsafe { std::slice::from_raw_parts(text.ptr, text.len) })
}

#[cfg(test)]
mod tests {
   use super::*;

   const LAYOUT: CodecWriter = CodecWriter {
      write:    0,
      name:     0,
      kind:     0x18,
      priority: 0x30,
      encode:   0x36,
      size:     0x40,
   };

   fn codec(name: &'static str, kind: &'static str, encode: u8) -> [u64; 8] {
      let mut words = [0_u64; 8];
      words[1] = name.as_ptr() as u64;
      words[2] = name.len() as u64;
      words[4] = kind.as_ptr() as u64;
      words[5] = kind.len() as u64;
      words[6] = 3000 | u64::from(encode) << 48;
      words[7] = 99;
      words
   }

   fn rank(words: &[u64; 8]) -> Option<u32> {
      let wanted = Wanted {
         first:  VideoCodec::Av1,
         second: Some(VideoCodec::H264),
      };
      let copy = unsafe { ranked(&LAYOUT, words.as_ptr().cast(), wanted) }?;
      assert_eq!(copy[7], 99);
      Some(copy[6] as u32)
   }

   #[test]
   fn only_the_picked_codecs_move_to_the_front() {
      assert_eq!(rank(&codec("AV1", "video", 1)), Some(FIRST));
      assert_eq!(rank(&codec("H264", "video", 1)), Some(SECOND));
      assert_eq!(rank(&codec("VP8", "video", 1)), None);
      assert_eq!(rank(&codec("opus", "audio", 1)), None);
   }

   #[test]
   fn a_codec_this_computer_cannot_send_is_left_alone() {
      assert_eq!(rank(&codec("AV1", "video", 0)), None);
      assert_eq!(rank(&codec("AV1", "video", 2)), None);
   }
}
