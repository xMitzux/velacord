use std::{
   fs,
   io::{
      self,
      Write as _,
   },
   os::unix::fs::{
      DirBuilderExt as _,
      MetadataExt as _,
      PermissionsExt as _,
   },
   path::{
      Path,
      PathBuf,
   },
   process::{
      Child,
      Command,
      Stdio,
   },
   sync::atomic::{
      AtomicBool,
      Ordering,
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::AudioRefusal;

#[cfg(target_os = "linux")]
#[path = "gst.rs"]
mod gst;
#[path = "players.rs"]
mod players;

const MAC: bool = cfg!(target_os = "macos");
const SETTLE: Duration = Duration::from_millis(300);
const STEP: Duration = Duration::from_millis(50);
const SPEECH_MOST: Duration = Duration::from_secs(300);

pub fn sound_dir() -> io::Result<PathBuf> {
   let me = unsafe { libc::getuid() };
   let dir = std::env::var_os("XDG_RUNTIME_DIR")
      .map(PathBuf::from)
      .filter(|dir| dir.is_absolute() && dir.is_dir())
      .unwrap_or_else(std::env::temp_dir)
      .join(format!("velacord-sounds-{me}"));
   fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
   let found = fs::symlink_metadata(&dir)?;
   if !found.is_dir() || found.uid() != me {
      return Err(io::Error::new(
         io::ErrorKind::PermissionDenied,
         format!("{} belongs to someone else", dir.display()),
      ));
   }
   Ok(dir)
}

fn program(name: &str) -> Option<PathBuf> {
   let path = std::env::var_os("PATH").unwrap_or_default();
   std::env::split_paths(&path)
      .filter(|dir| dir.is_absolute())
      .chain(["/usr/bin", "/usr/local/bin", "/bin"].map(PathBuf::from))
      .map(|dir| dir.join(name))
      .find(|file| {
         fs::metadata(file).is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0)
      })
}

pub struct Helper(Child);

impl Helper {
   fn start(program: &Path, args: &[String], input: Option<&str>) -> io::Result<Self> {
      let mut child = Command::new(program)
         .args(args)
         .env_remove("LD_PRELOAD")
         .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
         .stdout(Stdio::null())
         .stderr(Stdio::null())
         .spawn()?;
      if let Some(input) = input
         && let Some(mut pipe) = child.stdin.take()
         && let Err(err) = pipe.write_all(input.as_bytes())
      {
         log::warn!("audio: {}: {err}", program.display());
      }
      Ok(Self(child))
   }

   fn running(&mut self) -> bool {
      matches!(self.0.try_wait(), Ok(None))
   }

   fn failed(&mut self) -> bool {
      match self.0.try_wait() {
         Ok(None) => false,
         Ok(Some(status)) => !status.success(),
         Err(_) => true,
      }
   }
}

impl Drop for Helper {
   fn drop(&mut self) {
      if self.running() {
         let _ = self.0.kill();
      }
      let _ = self.0.wait();
   }
}

pub enum Sound {
   #[cfg(target_os = "linux")]
   Stream(gst::Stream),
   Helper(Helper),
}

impl Sound {
   pub fn start(
      path: &Path,
      _id: u64,
      volume: u8,
      stop: &AtomicBool,
   ) -> Result<Self, AudioRefusal> {
      let text = path.to_str().ok_or(AudioRefusal::Unreadable)?;
      let mut tried = false;
      #[cfg(target_os = "linux")]
      match gst::Stream::start(path, volume, stop) {
         Some(Ok(stream)) => return Ok(Self::Stream(stream)),
         Some(Err(err)) => {
            log::warn!("sound: GStreamer could not play {text}: {err}");
            tried = true;
         },
         None => {},
      }
      for (name, args) in players::players(text, volume, MAC) {
         if stop.load(Ordering::Acquire) {
            return Err(AudioRefusal::Failed);
         }
         let Some(found) = program(name) else {
            continue;
         };
         tried = true;
         let mut helper = match Helper::start(&found, &args, None) {
            Ok(helper) => helper,
            Err(err) => {
               log::warn!("sound: {name}: {err}");
               continue;
            },
         };
         let started = Instant::now();
         while helper.running() && started.elapsed() < SETTLE && !stop.load(Ordering::Acquire) {
            thread::sleep(STEP);
         }
         if !helper.failed() {
            return Ok(Self::Helper(helper));
         }
         log::warn!("sound: {name} could not play {text}");
      }
      if tried {
         return Err(AudioRefusal::Unreadable);
      }
      log::warn!("sound: no GStreamer, pw-play, paplay or aplay on this computer");
      Err(AudioRefusal::Failed)
   }

   pub fn playing(&mut self) -> bool {
      match self {
         #[cfg(target_os = "linux")]
         Self::Stream(stream) => stream.playing(),
         Self::Helper(helper) => helper.running(),
      }
   }
}

pub fn can_speak() -> bool {
   let found = players::speakers("", 0, 0, MAC)
      .iter()
      .any(|(name, _)| program(name).is_some());
   if !found {
      log::warn!("speech: no spd-say, espeak-ng or espeak on this computer");
   }
   found
}

pub struct Voice;

impl Voice {
   #[expect(
      clippy::unnecessary_wraps,
      reason = "the Windows voice can fail to start"
   )]
   pub const fn start() -> Result<Self, String> {
      Ok(Self)
   }

   pub fn say(&mut self, text: &str, volume: u8, rate: i8, hushed: &dyn Fn() -> bool) {
      for (name, args) in players::speakers(text, volume, rate, MAC) {
         let Some(found) = program(name) else {
            continue;
         };
         let piped = MAC || args.last().is_some_and(|arg| arg == players::SPEECH_INPUT);
         let input = piped.then(|| players::spoken_input(text, volume, MAC));
         let mut helper = match Helper::start(&found, &args, input.as_deref()) {
            Ok(helper) => helper,
            Err(err) => {
               log::warn!("speech: {name}: {err}");
               continue;
            },
         };
         let started = Instant::now();
         while helper.running() {
            if hushed() || started.elapsed() >= SPEECH_MOST {
               drop(helper);
               if name == "spd-say" {
                  quiet(&found);
               }
               return;
            }
            thread::sleep(STEP);
         }
         if !helper.failed() {
            return;
         }
         log::warn!("speech: {name} could not speak");
      }
   }
}

fn quiet(program: &Path) {
   match Helper::start(program, &["-S".to_owned()], None) {
      Ok(mut helper) => {
         let started = Instant::now();
         while helper.running() && started.elapsed() < Duration::from_secs(1) {
            thread::sleep(STEP);
         }
      },
      Err(err) => log::warn!("speech: could not stop: {err}"),
   }
}
