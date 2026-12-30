use std::{
   ffi::c_void,
   ptr::{
      null,
      null_mut,
   },
   sync::{
      Arc,
      atomic::{
         AtomicU32,
         Ordering,
      },
      mpsc::{
         self,
         Sender,
      },
   },
   time::Duration,
};

use crate::voice_buffer::ring::{
   CHANNELS,
   RATE,
};

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);

pub type Raw = *mut *const usize;

static AUDIO_CLIENT: Guid = Guid(0x1CB9_AD4C, 0xDBFA, 0x4C32, [
   0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2,
]);
static CAPTURE_CLIENT: Guid = Guid(0xC8AD_BD64, 0xE71E, 0x48A0, [
   0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17,
]);
static DEVICE_LIST: Guid = Guid(0xBCDE_0395, 0xE52F, 0x467C, [
   0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E,
]);
static DEVICE_LIST_CALLS: Guid = Guid(0xA956_64D2, 0x9614, 0x4F35, [
   0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6,
]);
const UNKNOWN: Guid = Guid(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const AGILE: Guid = Guid(0x94EA_2B94, 0xE9CC, 0x49E0, [
   0xC0, 0xFF, 0xEE, 0x64, 0xCA, 0x8F, 0x5B, 0x90,
]);
const ACTIVATED: Guid = Guid(0x41D9_49AB, 0x9862, 0x444A, [
   0x80, 0xF6, 0xC2, 0x61, 0x33, 0x4D, 0xA5, 0xEB,
]);

const NO_INTERFACE: i32 = 0x8000_4002_u32.cast_signed();
const MULTITHREADED: u32 = 0;
const ALL_CONTEXTS: u32 = 0x17;
const MICROPHONES: u32 = 1;
const COMMUNICATION: u32 = 2;
const SHARED: u32 = 0;
const LOOPBACK: u32 = 0x0002_0000;
const CONVERT: u32 = 0x8000_0000 | 0x0800_0000;
const BUFFER_TICKS: i64 = 2_000_000;
const SILENT: u32 = 2;
const STAMP_WRONG: u32 = 4;
const BLOB: u16 = 65;
const PROCESS_LOOPBACK: u32 = 1;
const ACTIVATION_WAIT: Duration = Duration::from_secs(5);

#[link(name = "ole32")]
unsafe extern "system" {
   fn CoInitializeEx(reserved: *mut c_void, mode: u32) -> i32;
   fn CoUninitialize();
   fn CoCreateInstance(
      kind: *const Guid,
      whole: *mut c_void,
      runs_in: u32,
      wanted: *const Guid,
      made: *mut Raw,
   ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
   fn LoadLibraryW(name: *const u16) -> *mut u8;
   fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
   fn QueryPerformanceCounter(count: *mut i64) -> i32;
   fn QueryPerformanceFrequency(count: *mut i64) -> i32;
}

type ActivateCall = unsafe extern "system" fn(
   *const u16,
   *const Guid,
   *const Variant,
   *mut Handler,
   *mut Raw,
) -> i32;

#[repr(C)]
struct Target {
   kind:    u32,
   process: u32,
   mode:    u32,
}

#[repr(C)]
struct Variant {
   kind:     u16,
   reserved: [u16; 3],
   size:     u32,
   data:     *const Target,
}

#[repr(C, packed(2))]
struct Format {
   tag:         u16,
   channels:    u16,
   rate:        u32,
   bytes_rate:  u32,
   bytes_frame: u16,
   bits:        u16,
   extra:       u16,
}

static FORMAT: Format = Format {
   tag:         1,
   channels:    CHANNELS as u16,
   rate:        RATE as u32,
   bytes_rate:  RATE as u32 * CHANNELS as u32 * 2,
   bytes_frame: CHANNELS as u16 * 2,
   bits:        16,
   extra:       0,
};

pub unsafe fn method<F: Copy>(object: Raw, index: usize) -> F {
   unsafe { std::mem::transmute_copy(&*(*object).add(index)) }
}

pub struct Com(Raw);

impl Com {
   pub const fn raw(&self) -> Raw {
      self.0
   }

   pub fn new(code: i32, object: Raw, what: &str) -> Result<Self, String> {
      if code < 0 || object.is_null() {
         return Err(format!("{what}: {code:#x}"));
      }
      Ok(Self(object))
   }
}

impl Drop for Com {
   fn drop(&mut self) {
      unsafe { method::<unsafe extern "system" fn(Raw) -> u32>(self.0, 2)(self.0) };
   }
}

pub struct Apartment;

impl Apartment {
   pub fn enter() -> Option<Self> {
      (unsafe { CoInitializeEx(null_mut(), MULTITHREADED) } >= 0).then_some(Self)
   }
}

impl Drop for Apartment {
   fn drop(&mut self) {
      unsafe { CoUninitialize() };
   }
}

#[repr(C)]
struct HandlerCalls {
   query:     unsafe extern "system" fn(*mut Handler, *const Guid, *mut *mut Handler) -> i32,
   add:       unsafe extern "system" fn(*mut Handler) -> u32,
   release:   unsafe extern "system" fn(*mut Handler) -> u32,
   activated: unsafe extern "system" fn(*mut Handler, Raw) -> i32,
}

#[repr(C)]
struct Handler {
   calls: *const HandlerCalls,
   uses:  AtomicU32,
   tell:  Sender<()>,
}

static HANDLER_CALLS: HandlerCalls = HandlerCalls {
   query:     answer_query,
   add:       handler_add,
   release:   answer_release,
   activated: handler_activated,
};

unsafe extern "system" fn answer_query(
   this: *mut Handler,
   wanted: *const Guid,
   object: *mut *mut Handler,
) -> i32 {
   let wanted = unsafe { *wanted };
   if ![UNKNOWN, AGILE, ACTIVATED].contains(&wanted) {
      unsafe { *object = null_mut() };
      return NO_INTERFACE;
   }
   unsafe {
      handler_add(this);
      *object = this;
   }
   0
}

unsafe extern "system" fn handler_add(this: *mut Handler) -> u32 {
   unsafe { &(*this).uses }.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn answer_release(this: *mut Handler) -> u32 {
   let left = unsafe { &(*this).uses }.fetch_sub(1, Ordering::AcqRel) - 1;
   if left == 0 {
      drop(unsafe { Box::from_raw(this) });
   }
   left
}

unsafe extern "system" fn handler_activated(this: *mut Handler, _operation: Raw) -> i32 {
   if unsafe { &(*this).tell }.send(()).is_err() {
      log::info!("voice buffer: Windows answered after the wait was over");
   }
   0
}

fn wide(text: &str) -> Vec<u16> {
   text.encode_utf16().chain([0]).collect()
}

fn discord_sound() -> Result<Com, String> {
   let library = unsafe { LoadLibraryW(wide("mmdevapi.dll").as_ptr()) };
   if library.is_null() {
      return Err("mmdevapi is missing".to_owned());
   }
   let activate = unsafe {
      GetProcAddress(
         library.cast(),
         c"ActivateAudioInterfaceAsync".as_ptr().cast(),
      )
   };
   if activate.is_null() {
      return Err("this Windows can't record one program".to_owned());
   }
   let activate = unsafe { std::mem::transmute::<*mut c_void, ActivateCall>(activate) };
   let target = Target {
      kind:    PROCESS_LOOPBACK,
      process: std::process::id(),
      mode:    0,
   };
   let asked = Variant {
      kind:     BLOB,
      reserved: [0; 3],
      size:     size_of::<Target>() as u32,
      data:     &raw const target,
   };
   let (tell, told) = mpsc::channel();
   let handler = Box::into_raw(Box::new(Handler {
      calls: &raw const HANDLER_CALLS,
      uses: AtomicU32::new(1),
      tell,
   }));
   let mut operation: Raw = null_mut();
   let code = unsafe {
      activate(
         wide("VAD\\Process_Loopback").as_ptr(),
         &raw const AUDIO_CLIENT,
         &raw const asked,
         handler,
         &raw mut operation,
      )
   };
   let waited = if code >= 0 {
      told.recv_timeout(ACTIVATION_WAIT).is_ok()
   } else {
      false
   };
   unsafe { answer_release(handler) };
   let operation = Com::new(code, operation, "asking for Discord's sound")?;
   if !waited {
      return Err("Windows didn't answer in time".to_owned());
   }
   let mut answer = 0_i32;
   let mut client: Raw = null_mut();
   let code = unsafe {
      method::<unsafe extern "system" fn(Raw, *mut i32, *mut Raw) -> i32>(operation.0, 3)(
         operation.0,
         &raw mut answer,
         &raw mut client,
      )
   };
   Com::new(
      if code < 0 { code } else { answer },
      client,
      "Discord's sound",
   )
}

fn microphone(chosen: Option<&str>) -> Result<Com, String> {
   let mut devices: Raw = null_mut();
   let code = unsafe {
      CoCreateInstance(
         &raw const DEVICE_LIST,
         null_mut(),
         ALL_CONTEXTS,
         &raw const DEVICE_LIST_CALLS,
         &raw mut devices,
      )
   };
   let devices = Com::new(code, devices, "the list of microphones")?;
   let device =
      chosen
         .and_then(|id| {
            let mut device: Raw = null_mut();
            let id = wide(id);
            let code =
               unsafe {
                  method::<unsafe extern "system" fn(Raw, *const u16, *mut Raw) -> i32>(
                     devices.0, 5,
                  )(devices.0, id.as_ptr(), &raw mut device)
               };
            Com::new(code, device, "your chosen microphone").ok()
         })
         .map_or_else(
            || {
               let mut device: Raw = null_mut();
               let code =
                  unsafe {
                     method::<unsafe extern "system" fn(Raw, u32, u32, *mut Raw) -> i32>(
                        devices.0, 4,
                     )(devices.0, MICROPHONES, COMMUNICATION, &raw mut device)
                  };
               Com::new(code, device, "the one Windows uses")
            },
            Ok,
         )?;
   let mut client: Raw = null_mut();
   let code = unsafe {
      method::<unsafe extern "system" fn(Raw, *const Guid, u32, *const c_void, *mut Raw) -> i32>(
         device.0, 3,
      )(
         device.0,
         &raw const AUDIO_CLIENT,
         ALL_CONTEXTS,
         null(),
         &raw mut client,
      )
   };
   Com::new(code, client, "getting at the microphone")
}

pub enum Source {
   Discord,
   Microphone(Option<Arc<str>>),
}

pub struct Packet<'a> {
   pub samples: &'a [i16],
   pub ticks:   Option<u64>,
}

pub struct Stream {
   packets: Com,
   client:  Com,
}

impl Stream {
   pub fn open(source: &Source) -> Result<Self, String> {
      let (client, flags) = match source {
         Source::Discord => (discord_sound()?, LOOPBACK | CONVERT),
         Source::Microphone(chosen) => (microphone(chosen.as_deref())?, CONVERT),
      };
      let code = unsafe {
         method::<
            unsafe extern "system" fn(Raw, u32, u32, i64, i64, *const Format, *const Guid) -> i32,
         >(client.0, 3)(
            client.0,
            SHARED,
            flags,
            BUFFER_TICKS,
            0,
            &raw const FORMAT,
            null(),
         )
      };
      if code < 0 {
         return Err(format!("setting up the recording: {code:#x}"));
      }
      let mut packets: Raw = null_mut();
      let code = unsafe {
         method::<unsafe extern "system" fn(Raw, *const Guid, *mut Raw) -> i32>(client.0, 14)(
            client.0,
            &raw const CAPTURE_CLIENT,
            &raw mut packets,
         )
      };
      let packets = Com::new(code, packets, "reading the sound")?;
      let code = unsafe { method::<unsafe extern "system" fn(Raw) -> i32>(client.0, 10)(client.0) };
      if code < 0 {
         return Err(format!("starting the recording: {code:#x}"));
      }
      Ok(Self { packets, client })
   }

   pub fn drain(&self, mut each: impl FnMut(Packet<'_>)) -> Result<(), String> {
      loop {
         let mut data = null_mut::<i16>();
         let (mut frames, mut flags) = (0_u32, 0_u32);
         let (mut position, mut ticks) = (0_u64, 0_u64);
         let code = unsafe {
            method::<
               unsafe extern "system" fn(
                  Raw,
                  *mut *mut i16,
                  *mut u32,
                  *mut u32,
                  *mut u64,
                  *mut u64,
               ) -> i32,
            >(self.packets.0, 3)(
               self.packets.0,
               &raw mut data,
               &raw mut frames,
               &raw mut flags,
               &raw mut position,
               &raw mut ticks,
            )
         };
         if code < 0 {
            return Err(format!("the sound stopped: {code:#x}"));
         }
         if frames == 0 {
            return Ok(());
         }
         if flags & SILENT == 0 && !data.is_null() {
            let samples = unsafe { std::slice::from_raw_parts(data, frames as usize * CHANNELS) };
            each(Packet {
               samples,
               ticks: (flags & STAMP_WRONG == 0).then_some(ticks),
            });
         }
         let code = unsafe {
            method::<unsafe extern "system" fn(Raw, u32) -> i32>(self.packets.0, 4)(
               self.packets.0,
               frames,
            )
         };
         if code < 0 {
            return Err(format!("the sound stopped: {code:#x}"));
         }
      }
   }
}

impl Drop for Stream {
   fn drop(&mut self) {
      let code = unsafe {
         method::<unsafe extern "system" fn(Raw) -> i32>(self.client.0, 11)(self.client.0)
      };
      if code < 0 {
         log::info!("voice buffer: stopping a recording: {code:#x}");
      }
   }
}

pub fn now_ticks() -> u64 {
   let (mut count, mut rate) = (0_i64, 0_i64);
   unsafe {
      QueryPerformanceCounter(&raw mut count);
      QueryPerformanceFrequency(&raw mut rate);
   }
   let ticks = i128::from(count) * 10_000_000 / i128::from(rate.max(1));
   u64::try_from(ticks).unwrap_or(0)
}

#[cfg(test)]
mod tests {
   use std::time::Instant;

   use super::*;
   use crate::voice_buffer::ring::wav;

   #[link(name = "winmm")]
   unsafe extern "system" {
      fn PlaySoundW(sound: *const u8, module: isize, flags: u32) -> i32;
   }

   const FROM_MEMORY: u32 = 4;
   const DONT_WAIT: u32 = 1;

   fn heard(source: &Source, wait: Duration) -> (usize, i16) {
      let stream = Stream::open(source).unwrap();
      let (mut frames, mut loudest) = (0, 0);
      let since = Instant::now();
      while since.elapsed() < wait {
         std::thread::sleep(Duration::from_millis(20));
         stream
            .drain(|packet| {
               assert!(
                  packet
                     .ticks
                     .is_none_or(|ticks| ticks.abs_diff(now_ticks()) < 20_000_000)
               );
               frames += packet.samples.len() / CHANNELS;
               loudest = packet
                  .samples
                  .iter()
                  .fold(loudest, |most, &sample| most.max(sample.saturating_abs()));
            })
            .unwrap();
      }
      (frames, loudest)
   }

   #[test]
   #[ignore = "plays a very quiet tone on this computer"]
   fn records_the_sound_of_this_program_only() {
      let _apartment = Apartment::enter().unwrap();
      let (_, before) = heard(&Source::Discord, Duration::from_millis(500));
      let tone = (0..48_000 * 2)
         .map(|at| {
            let wave = f64::from(at / 2) * 440.0 * std::f64::consts::TAU / 48_000.0;
            (wave.sin() * 60.0) as i16
         })
         .collect::<Vec<_>>();
      let file = wav(&tone);
      assert_ne!(
         unsafe { PlaySoundW(file.as_ptr(), 0, FROM_MEMORY | DONT_WAIT) },
         0
      );
      let (frames, loudest) = heard(&Source::Discord, Duration::from_millis(1500));
      println!("before {before}, frames {frames}, loudest {loudest}");
      assert!(before <= 2);
      assert!(frames > 24_000 && loudest > 0);
   }

   #[test]
   #[ignore = "opens the microphone for a moment and keeps nothing"]
   fn opens_the_microphone() {
      let _apartment = Apartment::enter().unwrap();
      let (frames, _) = heard(&Source::Microphone(None), Duration::from_millis(600));
      println!("frames {frames}");
      assert!(frames > 10_000);
   }
}
