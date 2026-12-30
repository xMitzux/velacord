use std::{
   fs,
   io::Write,
   sync::{
      Arc,
      Mutex,
      MutexGuard,
      PoisonError,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
   thread::JoinHandle,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::{
   RecordingRefusal,
   store::Microphone,
};

use crate::voice_buffer::{
   capture::{
      Apartment,
      Source,
      Stream,
      now_ticks,
   },
   ring::{
      CHANNELS,
      Follow,
      Ring,
      nth_frame,
      wav,
   },
};

mod capture;
mod folder;
mod ring;

const LOOK: Duration = Duration::from_millis(20);
const RETRY: Duration = Duration::from_secs(2);
const MOST_FILES: u32 = 100;

struct Shared {
   ring:       Mutex<Ring>,
   stop:       AtomicBool,
   microphone: AtomicBool,
}

impl Shared {
   fn ring(&self) -> MutexGuard<'_, Ring> {
      self.ring.lock().unwrap_or_else(PoisonError::into_inner)
   }

   fn stopped(&self) -> bool {
      self.stop.load(Ordering::Acquire)
   }
}

struct Buffer {
   owner:   String,
   shared:  Arc<Shared>,
   threads: Vec<JoinHandle<()>>,
}

impl Drop for Buffer {
   fn drop(&mut self) {
      self.shared.stop.store(true, Ordering::Release);
      for thread in self.threads.drain(..) {
         if thread.join().is_err() {
            log::warn!("voice buffer: a recording thread crashed");
         }
      }
      log::info!("voice buffer: off, the sound is gone from memory");
   }
}

static CURRENT: Mutex<Option<Buffer>> = Mutex::new(None);

fn current() -> MutexGuard<'static, Option<Buffer>> {
   CURRENT.lock().unwrap_or_else(PoisonError::into_inner)
}

fn sending_microphone() -> Option<Microphone> {
   let files = phoenix_runtime::state()?.folder_for_files();
   phoenix_runtime::store::microphone(&files).filter(|microphone| !microphone.push_to_talk)
}

fn rest(shared: &Shared, how_long: Duration) {
   let since = Instant::now();
   while since.elapsed() < how_long && !shared.stopped() {
      std::thread::sleep(LOOK);
   }
}

fn listen(shared: &Shared, is_microphone: bool) {
   let Some(_apartment) = Apartment::enter() else {
      log::warn!("voice buffer: Windows sound isn't available on this thread");
      return;
   };
   let what = if is_microphone {
      "microphone"
   } else {
      "Discord's sound"
   };
   let mut told = false;
   let mut left_out = false;
   while !shared.stopped() {
      if is_microphone && !shared.microphone.load(Ordering::Acquire) {
         rest(shared, LOOK);
         continue;
      }
      let microphone = if is_microphone {
         let Some(found) = sending_microphone() else {
            if !left_out {
               log::info!(
                  "voice buffer: push to talk is on or unknown, leaving the microphone out"
               );
               left_out = true;
            }
            rest(shared, RETRY);
            continue;
         };
         Some(found)
      } else {
         None
      };
      left_out = false;
      let source = microphone.as_ref().map_or(Source::Discord, |found| {
         Source::Microphone(found.device.as_deref().map(Arc::from))
      });
      let ended = match Stream::open(&source) {
         Ok(stream) => {
            log::info!("voice buffer: keeping {what}");
            told = false;
            follow(shared, &stream, microphone.as_ref())
         },
         Err(err) => Err(err),
      };
      if let Err(err) = ended {
         if !told {
            log::warn!("voice buffer: {what}: {err}");
            told = true;
         }
         rest(shared, RETRY);
      }
   }
}

fn follow(shared: &Shared, stream: &Stream, microphone: Option<&Microphone>) -> Result<(), String> {
   let mut place = Follow::default();
   let mut checked = Instant::now();
   while !shared.stopped() {
      std::thread::sleep(LOOK);
      if microphone.is_some() && !shared.microphone.load(Ordering::Acquire) {
         log::info!("voice buffer: closed the microphone");
         return Ok(());
      }
      stream.drain(|packet| {
         let frames = (packet.samples.len() / CHANNELS) as u64;
         let stamped = packet
            .ticks
            .map_or_else(|| nth_frame(now_ticks()).saturating_sub(frames), nth_frame);
         let at = place.place(stamped, frames);
         shared.ring().mix(at, packet.samples);
      })?;
      if let Some(microphone) = microphone
         && checked.elapsed() >= RETRY
      {
         checked = Instant::now();
         if sending_microphone().as_ref() != Some(microphone) {
            return Ok(());
         }
      }
   }
   Ok(())
}

pub fn start(owner: &str, seconds: u32, microphone: bool) -> Result<(), RecordingRefusal> {
   let mut held = current();
   if held.as_ref().is_some_and(|buffer| buffer.owner != owner) {
      return Err(RecordingRefusal::Busy);
   }
   *held = None;
   let shared = Arc::new(Shared {
      ring:       Mutex::new(Ring::new(seconds, nth_frame(now_ticks()))),
      stop:       AtomicBool::new(false),
      microphone: AtomicBool::new(microphone),
   });
   let mut buffer = Buffer {
      owner:   owner.to_owned(),
      shared:  Arc::clone(&shared),
      threads: Vec::new(),
   };
   for is_microphone in [false, true] {
      let shared = Arc::clone(&shared);
      let spawned = std::thread::Builder::new()
         .name("velacord-voice-buffer".to_owned())
         .spawn(move || listen(&shared, is_microphone));
      match spawned {
         Ok(thread) => buffer.threads.push(thread),
         Err(err) => {
            log::warn!("voice buffer: starting a thread: {err}");
            return Err(RecordingRefusal::Failed);
         },
      }
   }
   *held = Some(buffer);
   log::info!("voice buffer: keeping the last {seconds} seconds in memory for {owner}");
   Ok(())
}

pub fn set_microphone(owner: &str, on: bool) {
   if let Some(buffer) = current().as_ref().filter(|buffer| buffer.owner == owner) {
      buffer.shared.microphone.store(on, Ordering::Release);
   }
}

pub fn stop(owner: &str) {
   let mut held = current();
   if held.as_ref().is_some_and(|buffer| buffer.owner == owner) {
      *held = None;
   }
}

pub fn save(owner: &str) -> Result<String, RecordingRefusal> {
   let shared = current()
      .as_ref()
      .filter(|buffer| buffer.owner == owner)
      .map(|buffer| Arc::clone(&buffer.shared))
      .ok_or(RecordingRefusal::NothingYet)?;
   let sound = {
      let mut ring = shared.ring();
      ring.reach(nth_frame(now_ticks()));
      ring.sound()
   };
   if sound.is_empty() {
      return Err(RecordingRefusal::NothingYet);
   }
   write(&wav(&sound)).map_err(|err| {
      log::warn!("voice buffer: saving: {err}");
      RecordingRefusal::Failed
   })
}

pub fn folder() -> String {
   folder::shown()
}

pub fn pick_folder() -> Result<String, RecordingRefusal> {
   let window = crate::system::biggest_window().ok_or(RecordingRefusal::Failed)?;
   folder::pick(window).map_err(|err| {
      log::warn!("voice buffer: choosing a folder: {err}");
      RecordingRefusal::Failed
   })?;
   Ok(folder::shown())
}

fn write(file: &[u8]) -> Result<String, String> {
   let folder = folder::target()?;
   let stem = format!("Voice {}", local_time());
   for copy in 1..=MOST_FILES {
      let name = if copy == 1 {
         format!("{stem}.wav")
      } else {
         format!("{stem} ({copy}).wav")
      };
      let path = folder.join(name);
      match fs::File::create_new(&path) {
         Ok(mut target) => {
            target.write_all(file).map_err(|err| err.to_string())?;
            return Ok(folder::short(&path));
         },
         Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {},
         Err(err) => return Err(err.to_string()),
      }
   }
   Err("no free file name".to_owned())
}

#[link(name = "kernel32")]
unsafe extern "system" {
   fn GetLocalTime(time: *mut [u16; 8]);
}

fn local_time() -> String {
   let mut time = [0_u16; 8];
   unsafe { GetLocalTime(&raw mut time) };
   let [year, month, _, day, hour, minute, second, _] = time;
   format!("{year:04}-{month:02}-{day:02} {hour:02}-{minute:02}-{second:02}")
}
