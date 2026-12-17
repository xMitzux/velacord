use std::{
   collections::VecDeque,
   path::PathBuf,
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

#[cfg(windows)]
#[path = "audio/windows.rs"]
mod native;
#[cfg(not(windows))]
#[path = "audio/unix.rs"]
mod native;
#[cfg(all(windows, test))]
#[path = "audio/players.rs"]
mod players;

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

struct TempSound(PathBuf);

impl Drop for TempSound {
   fn drop(&mut self) {
      let _ = std::fs::remove_file(&self.0);
   }
}

fn temp_sound(id: u64, bytes: &[u8]) -> Result<TempSound, AudioRefusal> {
   let kind = sniff(bytes).ok_or(AudioRefusal::Unreadable)?;
   let dir = native::sound_dir().map_err(|err| {
      log::warn!("sound: no folder for it: {err}");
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
   let (opened_tx, opened_rx) = mpsc::channel();
   let spawned = thread::Builder::new()
      .name("velacord-sound".to_owned())
      .spawn(move || {
         let mut sound = match native::Sound::start(&path, id, volume.min(100), &stop) {
            Ok(sound) => sound,
            Err(refusal) => {
               let _ = opened_tx.send(Err(refusal));
               drop(temp);
               finished();
               return;
            },
         };
         let _ = opened_tx.send(Ok(()));
         let started = Instant::now();
         while !stop.load(Ordering::Acquire)
            && started.elapsed() < Duration::from_secs(SOUND_SECONDS_MAX)
         {
            thread::sleep(POLL);
            if !sound.playing() {
               break;
            }
         }
         drop(sound);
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
   let mut voice = match native::Voice::start() {
      Ok(voice) => voice,
      Err(err) => {
         let _ = ready.send(Err(err));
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
      voice.say(
         &said.text,
         said.volume.min(100),
         said.rate.clamp(-10, 10),
         &|| lock(&QUEUE).hush,
      );
   }
}

pub fn speak(plugin: &str, text: &str, volume: u8, rate: i8) -> Result<(), AudioRefusal> {
   if !native::can_speak() || !speech_ready() {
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
   fn plays_a_silent_wav() {
      assert_eq!(play("test", SoundSource::Bytes(silent_wav()), 0), Ok(()));
      thread::sleep(Duration::from_millis(400));
      assert!(lock(&PLAYING).is_empty());
   }

}
