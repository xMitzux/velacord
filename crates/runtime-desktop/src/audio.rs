use std::{
   collections::VecDeque,
   ffi::c_void,
   path::{
      Path,
      PathBuf,
   },
   ptr,
   sync::{
      Arc,
      Condvar,
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU64,
         Ordering,
      },
      mpsc,
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::{
   AudioRefusal,
   SoundSource,
   wasm::media::sniff,
};

const PLAYING_MAX: usize = 4;
const QUEUED_SPEECH_MAX: usize = 20;
const SOUND_SECONDS_MAX: u64 = 120;
const OPEN_WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(100);

static NEXT_SOUND: AtomicU64 = AtomicU64::new(1);
static PLAYING: Mutex<Vec<Playing>> = Mutex::new(Vec::new());

struct Playing {
   id:     u64,
   plugin: String,
   stop:   Arc<AtomicBool>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
   mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[link(name = "winmm")]
unsafe extern "system" {
   fn mciSendStringW(command: *const u16, answer: *mut u16, answer_len: u32, callback: isize)
   -> u32;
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
   let len = answer.iter().position(|&unit| unit == 0).unwrap_or(answer.len());
   Ok(String::from_utf16_lossy(&answer[..len]))
}

struct TempSound(PathBuf);

impl Drop for TempSound {
   fn drop(&mut self) {
      let _ = std::fs::remove_file(&self.0);
   }
}

fn temp_sound(id: u64, bytes: &[u8]) -> Result<TempSound, AudioRefusal> {
   let kind = sniff(bytes).ok_or(AudioRefusal::Unreadable)?;
   let dir = std::env::temp_dir().join("velacord-sounds");
   std::fs::create_dir_all(&dir).map_err(|err| {
      log::warn!("sound: {}: {err}", dir.display());
      AudioRefusal::Failed
   })?;
   let path = dir.join(format!(
      "{}-{id}.{}",
      std::process::id(),
      kind.extension()
   ));
   std::fs::write(&path, bytes).map_err(|err| {
      log::warn!("sound: {}: {err}", path.display());
      AudioRefusal::Failed
   })?;
   Ok(TempSound(path))
}

fn sound_path(path: &Path) -> Result<String, AudioRefusal> {
   let text = path.to_str().ok_or(AudioRefusal::Unreadable)?;
   if text.contains('"') {
      return Err(AudioRefusal::Unreadable);
   }
   Ok(text.to_owned())
}

pub fn play(plugin: &str, source: SoundSource, volume: u8) -> Result<(), AudioRefusal> {
   let id = NEXT_SOUND.fetch_add(1, Ordering::Relaxed);
   let stop = Arc::new(AtomicBool::new(false));
   {
      let mut playing = lock(&PLAYING);
      if playing.len() >= PLAYING_MAX {
         return Err(AudioRefusal::Busy);
      }
      playing.push(Playing {
         id,
         plugin: plugin.to_owned(),
         stop: Arc::clone(&stop),
      });
   }
   let finished = move || lock(&PLAYING).retain(|sound| sound.id != id);
   let (temp, path) = match source {
      SoundSource::Bytes(bytes) => {
         match temp_sound(id, &bytes) {
            Ok(temp) => {
               let path = temp.0.clone();
               (Some(temp), path)
            },
            Err(refusal) => {
               finished();
               return Err(refusal);
            },
         }
      },
      SoundSource::File(path) => (None, path),
   };
   let path = match sound_path(&path) {
      Ok(path) => path,
      Err(refusal) => {
         finished();
         return Err(refusal);
      },
   };
   let (opened_tx, opened_rx) = mpsc::channel();
   let spawned = thread::Builder::new()
      .name("velacord-sound".to_owned())
      .spawn(move || {
         let alias = format!("velacord{id}");
         let opened = mci(&format!("open \"{path}\" type mpegvideo alias {alias}"));
         if let Err(code) = opened {
            log::warn!("sound: could not open {path}: MCI error {code}");
            let _ = opened_tx.send(Err(AudioRefusal::Unreadable));
            drop(temp);
            finished();
            return;
         }
         let level = u32::from(volume.min(100)) * 10;
         let _ = mci(&format!("setaudio {alias} volume to {level}"));
         if let Err(code) = mci(&format!("play {alias}")) {
            log::warn!("sound: could not play {path}: MCI error {code}");
            let _ = mci(&format!("close {alias}"));
            let _ = opened_tx.send(Err(AudioRefusal::Failed));
            drop(temp);
            finished();
            return;
         }
         let _ = opened_tx.send(Ok(()));
         let started = Instant::now();
         while !stop.load(Ordering::Acquire)
            && started.elapsed() < Duration::from_secs(SOUND_SECONDS_MAX)
         {
            thread::sleep(POLL);
            match mci(&format!("status {alias} mode")) {
               Ok(mode) if mode.eq_ignore_ascii_case("playing") => {},
               _ => break,
            }
         }
         let _ = mci(&format!("stop {alias}"));
         let _ = mci(&format!("close {alias}"));
         drop(temp);
         finished();
      });
   if let Err(err) = spawned {
      log::warn!("sound: no thread: {err}");
      lock(&PLAYING).retain(|sound| sound.id != id);
      return Err(AudioRefusal::Failed);
   }
   opened_rx
      .recv_timeout(OPEN_WAIT)
      .unwrap_or(Err(AudioRefusal::Failed))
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
   unsafe { std::mem::transmute_copy(&*(*this).add(index)) }
}

unsafe fn release(this: Com) {
   unsafe { method::<unsafe extern "system" fn(Com) -> u32>(this, 2)(this) };
}

struct Voice(Com);

impl Voice {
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
      unsafe { method::<unsafe extern "system" fn(Com, u16) -> i32>(self.0, SET_VOLUME)(self.0, volume) }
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
      unsafe { method::<unsafe extern "system" fn(Com, i32) -> i32>(self.0, SET_RATE)(self.0, rate) }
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
         method::<unsafe extern "system" fn(Com, *const u16, u32, *mut u32) -> i32>(
            self.0, SPEAK,
         )(self.0, pointer, flags, ptr::null_mut())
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

struct Utterance {
   plugin: String,
   text:   String,
   volume: u8,
   rate:   i8,
}

struct Queue {
   waiting:  VecDeque<Utterance>,
   speaking: Option<String>,
   hush:     bool,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
   waiting:  VecDeque::new(),
   speaking: None,
   hush:     false,
});
static WAKE: Condvar = Condvar::new();
static READY: OnceLock<bool> = OnceLock::new();

fn speech_ready() -> bool {
   *READY.get_or_init(|| {
      let (ready_tx, ready_rx) = mpsc::channel();
      let spawned = thread::Builder::new()
         .name("velacord-speech".to_owned())
         .spawn(move || speech_worker(&ready_tx));
      if let Err(err) = spawned {
         log::warn!("speech: no thread: {err}");
         return false;
      }
      match ready_rx.recv_timeout(OPEN_WAIT) {
         Ok(Ok(())) => true,
         Ok(Err(err)) => {
            log::warn!("speech: {err}");
            false
         },
         Err(_) => {
            log::warn!("speech: the voice did not start in time");
            false
         },
      }
   })
}

fn speech_worker(ready: &mpsc::Sender<Result<(), String>>) {
   let com = unsafe { CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED) } >= 0;
   let voice = match Voice::create() {
      Ok(voice) => voice,
      Err(err) => {
         let _ = ready.send(Err(err));
         if com {
            unsafe { CoUninitialize() };
         }
         return;
      },
   };
   let _ = ready.send(Ok(()));
   loop {
      let said = {
         let mut queue = lock(&QUEUE);
         queue.speaking = None;
         queue.hush = false;
         let said = loop {
            if let Some(said) = queue.waiting.pop_front() {
               break said;
            }
            queue = WAKE.wait(queue).unwrap_or_else(PoisonError::into_inner);
         };
         queue.speaking = Some(said.plugin.clone());
         said
      };
      voice.set_volume(u16::from(said.volume.min(100)));
      voice.set_rate(i32::from(said.rate.clamp(-10, 10)));
      let hr = voice.speak(Some(&said.text), SPF_ASYNC | SPF_IS_NOT_XML);
      if hr < 0 {
         log::warn!("speech: could not speak: {hr:#x}");
         continue;
      }
      while !voice.wait(100) {
         if lock(&QUEUE).hush {
            voice.speak(None, SPF_ASYNC | SPF_PURGE_BEFORE_SPEAK);
            voice.wait(1000);
            break;
         }
      }
   }
}

pub fn speak(plugin: &str, text: &str, volume: u8, rate: i8) -> Result<(), AudioRefusal> {
   if !speech_ready() {
      return Err(AudioRefusal::Failed);
   }
   let mut queue = lock(&QUEUE);
   if queue.waiting.len() >= QUEUED_SPEECH_MAX {
      return Err(AudioRefusal::Busy);
   }
   queue.waiting.push_back(Utterance {
      plugin: plugin.to_owned(),
      text: text.to_owned(),
      volume,
      rate,
   });
   drop(queue);
   WAKE.notify_one();
   Ok(())
}

pub fn stop(plugin: &str) {
   for sound in lock(&PLAYING).iter().filter(|sound| sound.plugin == plugin) {
      sound.stop.store(true, Ordering::Release);
   }
   let mut queue = lock(&QUEUE);
   queue.waiting.retain(|said| said.plugin != plugin);
   if queue.speaking.as_deref() == Some(plugin) {
      queue.hush = true;
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn silent_wav() -> Vec<u8> {
      let samples = 800_u32;
      let data = samples * 2;
      let mut wav = Vec::new();
      wav.extend_from_slice(b"RIFF");
      wav.extend_from_slice(&(36 + data).to_le_bytes());
      wav.extend_from_slice(b"WAVEfmt ");
      wav.extend_from_slice(&16_u32.to_le_bytes());
      wav.extend_from_slice(&1_u16.to_le_bytes());
      wav.extend_from_slice(&1_u16.to_le_bytes());
      wav.extend_from_slice(&8000_u32.to_le_bytes());
      wav.extend_from_slice(&16000_u32.to_le_bytes());
      wav.extend_from_slice(&2_u16.to_le_bytes());
      wav.extend_from_slice(&16_u16.to_le_bytes());
      wav.extend_from_slice(b"data");
      wav.extend_from_slice(&data.to_le_bytes());
      wav.resize(wav.len() + data as usize, 0);
      wav
   }

   #[test]
   fn refuses_what_is_no_sound() {
      assert_eq!(
         play("test", SoundSource::Bytes(b"not a sound".to_vec()), 0),
         Err(AudioRefusal::Unreadable)
      );
   }

   #[test]
   #[ignore = "opens the sound device; run by hand"]
   fn plays_a_silent_wav_through_mci() {
      assert_eq!(play("test", SoundSource::Bytes(silent_wav()), 0), Ok(()));
      thread::sleep(Duration::from_millis(400));
      assert!(lock(&PLAYING).is_empty());
   }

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
