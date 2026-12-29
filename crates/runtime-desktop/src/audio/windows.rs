use std::{
   ffi::c_void,
   path::Path,
   ptr,
   sync::atomic::AtomicBool,
};

use phoenix_runtime::AudioRefusal;

#[link(name = "winmm")]
unsafe extern "system" {
   fn mciSendStringW(
      command: *const u16,
      answer: *mut u16,
      answer_len: u32,
      callback: isize,
   ) -> u32;
}

#[link(name = "ole32")]
unsafe extern "system" {
   fn CoInitializeEx(reserved: *mut c_void, mode: u32) -> i32;
   fn CoUninitialize();
   fn CoCreateInstance(
      clsid: *const Guid,
      outer: *mut c_void,
      context: u32,
      iid: *const Guid,
      object: *mut Com,
   ) -> i32;
}

fn wide(text: &str) -> Vec<u16> {
   text.encode_utf16().chain(Some(0)).collect()
}

fn mci(command: &str) -> Result<String, u32> {
   let command = wide(command);
   let mut answer = [0_u16; 128];
   let code = unsafe {
      mciSendStringW(
         command.as_ptr(),
         answer.as_mut_ptr(),
         u32::try_from(answer.len()).unwrap_or(0),
         0,
      )
   };
   if code != 0 {
      return Err(code);
   }
   let len = answer
      .iter()
      .position(|&unit| unit == 0)
      .unwrap_or(answer.len());
   Ok(String::from_utf16_lossy(&answer[..len]))
}

fn sound_path(path: &Path) -> Result<String, AudioRefusal> {
   let text = path.to_str().ok_or(AudioRefusal::Unreadable)?;
   if text.contains('"') {
      return Err(AudioRefusal::Unreadable);
   }
   Ok(text.to_owned())
}

pub struct Sound {
   alias: String,
}

impl Sound {
   pub fn start(
      path: &Path,
      id: u64,
      volume: u8,
      _stop: &AtomicBool,
   ) -> Result<Self, AudioRefusal> {
      let path = sound_path(path)?;
      let alias = format!("velacord{id}");
      if let Err(code) = mci(&format!("open \"{path}\" type mpegvideo alias {alias}")) {
         log::warn!("sound: could not open {path}: MCI error {code}");
         return Err(AudioRefusal::Unreadable);
      }
      let level = u32::from(volume.min(100)) * 10;
      let _ = mci(&format!("setaudio {alias} volume to {level}"));
      if let Err(code) = mci(&format!("play {alias}")) {
         log::warn!("sound: could not play {path}: MCI error {code}");
         let _ = mci(&format!("close {alias}"));
         return Err(AudioRefusal::Failed);
      }
      Ok(Self { alias })
   }

   pub fn playing(&mut self) -> bool {
      mci(&format!("status {} mode", self.alias))
         .is_ok_and(|mode| mode.eq_ignore_ascii_case("playing"))
   }
}

impl Drop for Sound {
   fn drop(&mut self) {
      let _ = mci(&format!("stop {}", self.alias));
      let _ = mci(&format!("close {}", self.alias));
   }
}

pub fn sound_dir() -> std::io::Result<std::path::PathBuf> {
   let dir = std::env::temp_dir().join("velacord-sounds");
   std::fs::create_dir_all(&dir)?;
   Ok(dir)
}

pub const fn can_speak() -> bool {
   true
}

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

type Com = *mut *const usize;

static CLSID_SP_VOICE: Guid = Guid(0x9674_9377, 0x3391, 0x11D2, [
   0x9E, 0xE3, 0x00, 0xC0, 0x4F, 0x79, 0x73, 0x96,
]);
static IID_ISP_VOICE: Guid = Guid(0x6C44_DF74, 0x72B9, 0x4992, [
   0xA1, 0xEC, 0xEF, 0x99, 0x6E, 0x04, 0x22, 0xD4,
]);

const COINIT_MULTITHREADED: u32 = 0;
const CLSCTX_ALL: u32 = 0x17;
const SPF_ASYNC: u32 = 1;
const SPF_PURGE_BEFORE_SPEAK: u32 = 2;
const SPF_IS_NOT_XML: u32 = 0x10;
const SPEAK: usize = 20;
const SET_RATE: usize = 28;
#[cfg(test)]
const GET_RATE: usize = 29;
const SET_VOLUME: usize = 30;
#[cfg(test)]
const GET_VOLUME: usize = 31;
const WAIT_UNTIL_DONE: usize = 32;

unsafe fn method<F: Copy>(this: Com, index: usize) -> F {
   let entry = unsafe { (*this).add(index) };
   unsafe { entry.cast::<F>().read() }
}

unsafe fn release(this: Com) {
   type Release = unsafe extern "system" fn(Com) -> u32;
   const RELEASE: usize = 2;
   unsafe { method::<Release>(this, RELEASE)(this) };
}

pub struct Voice(Com);

impl Voice {
   pub fn start() -> Result<Self, String> {
      let com = unsafe { CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED) } >= 0;
      let voice = Self::create();
      if com && voice.is_err() {
         unsafe { CoUninitialize() };
      }
      voice
   }

   pub fn say(&mut self, text: &str, volume: u8, rate: i8, hushed: &dyn Fn() -> bool) {
      self.set_volume(u16::from(volume));
      self.set_rate(i32::from(rate));
      let hr = self.speak(Some(text), SPF_ASYNC | SPF_IS_NOT_XML);
      if hr < 0 {
         log::warn!("speech: could not speak: {hr:#x}");
         return;
      }
      while !self.wait(100) {
         if hushed() {
            self.speak(None, SPF_ASYNC | SPF_PURGE_BEFORE_SPEAK);
            self.wait(1000);
            break;
         }
      }
   }

   fn create() -> Result<Self, String> {
      let mut object: Com = ptr::null_mut();
      let hr = unsafe {
         CoCreateInstance(
            &raw const CLSID_SP_VOICE,
            ptr::null_mut(),
            CLSCTX_ALL,
            &raw const IID_ISP_VOICE,
            &raw mut object,
         )
      };
      if hr < 0 || object.is_null() {
         return Err(format!("no speech voice: {hr:#x}"));
      }
      Ok(Self(object))
   }

   fn set_volume(&self, volume: u16) -> i32 {
      unsafe {
         method::<unsafe extern "system" fn(Com, u16) -> i32>(self.0, SET_VOLUME)(self.0, volume)
      }
   }

   #[cfg(test)]
   fn volume(&self) -> Option<u16> {
      let mut volume = 0_u16;
      let hr = unsafe {
         method::<unsafe extern "system" fn(Com, *mut u16) -> i32>(self.0, GET_VOLUME)(
            self.0,
            &raw mut volume,
         )
      };
      (hr >= 0).then_some(volume)
   }

   fn set_rate(&self, rate: i32) -> i32 {
      unsafe {
         method::<unsafe extern "system" fn(Com, i32) -> i32>(self.0, SET_RATE)(self.0, rate)
      }
   }

   #[cfg(test)]
   fn rate(&self) -> Option<i32> {
      let mut rate = 0_i32;
      let hr = unsafe {
         method::<unsafe extern "system" fn(Com, *mut i32) -> i32>(self.0, GET_RATE)(
            self.0,
            &raw mut rate,
         )
      };
      (hr >= 0).then_some(rate)
   }

   fn speak(&self, text: Option<&str>, flags: u32) -> i32 {
      let text = text.map(wide);
      let pointer = text.as_ref().map_or(ptr::null(), |text| text.as_ptr());
      unsafe {
         method::<unsafe extern "system" fn(Com, *const u16, u32, *mut u32) -> i32>(self.0, SPEAK)(
            self.0,
            pointer,
            flags,
            ptr::null_mut(),
         )
      }
   }

   fn wait(&self, ms: u32) -> bool {
      let hr = unsafe {
         method::<unsafe extern "system" fn(Com, u32) -> i32>(self.0, WAIT_UNTIL_DONE)(self.0, ms)
      };
      hr != 1
   }
}

impl Drop for Voice {
   fn drop(&mut self) {
      unsafe { release(self.0) };
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   #[ignore = "starts the speech engine; run by hand"]
   fn speech_vtable_round_trips_volume_and_rate() {
      let com = unsafe { CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED) } >= 0;
      let voice = Voice::create().expect("a speech voice");
      assert!(voice.set_volume(7) >= 0);
      assert_eq!(voice.volume(), Some(7));
      assert!(voice.set_rate(-3) >= 0);
      assert_eq!(voice.rate(), Some(-3));
      assert!(voice.set_volume(0) >= 0);
      assert!(voice.speak(Some("test"), SPF_ASYNC | SPF_IS_NOT_XML) >= 0);
      assert!(voice.wait(10_000));
      drop(voice);
      if com {
         unsafe { CoUninitialize() };
      }
   }
}
