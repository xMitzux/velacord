use std::{
   fs,
   io,
   mem,
   path::Path,
   sync::Mutex,
   thread,
   time::{
      Duration,
      Instant,
   },
};

use serde::{
   Deserialize,
   Serialize,
};
use wasmtime::component::Resource;

use crate::{
   LockFace,
   LockMood,
   PluginStatus,
   wasm::{
      Guest,
      bindings::velacord::api::{
         lock_screen::{
            Face,
            Host,
            HostLock,
            Mood,
         },
         view::Touch,
      },
      calls::{
         Target,
         touched,
      },
      files::valid_name,
      lock,
      next_id,
      starts,
      trouble::{
         Trouble,
         platform,
      },
   },
   whole_file,
};

const FILE: &str = "lock-screen.json";
const LOST: &str = "The lock stopped. Restart Discord to unlock.";
const MOST_TEXT: usize = 200;
const UNTIL_PLUGINS_RUN: Duration = Duration::from_secs(90);
const FOR_THE_START: Duration = Duration::from_secs(20);
const FOR_A_RELOAD: Duration = Duration::from_secs(3);
const FOR_A_COMEBACK: Duration = Duration::from_secs(45);
const LOOK_AGAIN: Duration = Duration::from_millis(250);

static SCREEN: Mutex<Option<Screen>> = Mutex::new(None);

struct Screen {
   id:     u64,
   plugin: String,
   holder: Holder,
}

enum Holder {
   Nobody {
      stage: Stage,
      since: Instant,
      typed: Option<String>,
   },
   Plugin {
      turn:   u64,
      target: Target,
   },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
   BeforePlugins,
   PluginsRun,
   Left,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
   Wait,
   Open,
   GiveUp,
}

impl Holder {
   fn nobody(stage: Stage) -> Self {
      Self::Nobody {
         stage,
         since: Instant::now(),
         typed: None,
      }
   }
}

impl Stage {
   fn next(self, waited: Duration, plugin: &PluginStatus) -> Next {
      let failed = matches!(plugin, PluginStatus::Failed(_));
      let after = |most, then| if waited < most { Next::Wait } else { then };
      match self {
         Self::BeforePlugins => after(UNTIL_PLUGINS_RUN, Next::Open),
         Self::PluginsRun if failed || !plugin.is_on() => Next::Open,
         Self::PluginsRun => after(FOR_THE_START, Next::Open),
         Self::Left if !plugin.is_on() => after(FOR_A_RELOAD, Next::Open),
         Self::Left if failed => Next::GiveUp,
         Self::Left => after(FOR_A_COMEBACK, Next::GiveUp),
      }
   }
}

#[derive(Serialize, Deserialize)]
struct Remembered {
   plugin: String,
   face:   LockFace,
}

pub struct Lock {
   id:     u64,
   turn:   u64,
   opened: bool,
}

impl Drop for Lock {
   fn drop(&mut self) {
      let holds = with_screen(self.id, |screen| {
         let holds = matches!(screen.holder, Holder::Plugin { turn, .. } if turn == self.turn);
         if holds && !self.opened {
            screen.holder = Holder::nobody(Stage::Left);
         }
         holds
      });
      if holds != Some(true) {
         return;
      }
      if self.opened {
         open(self.id);
      } else {
         wait_for_the_plugin(self.id);
      }
   }
}

impl Host for Guest {
   fn lock_now(&mut self, tag: u32, face: Face) -> Result<Resource<Lock>, Trouble> {
      let platform = platform()?;
      let face = self.face(face)?;
      let target = self.target(tag);
      let turn = next_id();
      let holder = Holder::Plugin {
         turn,
         target: target.clone(),
      };
      let (id, typed) = {
         let mut screen = lock(&SCREEN);
         match &mut *screen {
            Some(there) if there.plugin != self.plugin.name => return Err(Trouble::Busy),
            Some(there) => {
               let typed = match mem::replace(&mut there.holder, holder) {
                  Holder::Nobody { typed, .. } => typed,
                  Holder::Plugin { .. } => None,
               };
               (there.id, typed)
            },
            nobody => {
               let id = next_id();
               *nobody = Some(Screen {
                  id,
                  plugin: self.plugin.name.clone(),
                  holder,
               });
               (id, None)
            },
         }
      };
      if let Err(refused) = platform.show_lock(id, &face) {
         open(id);
         return Err(refused.into());
      }
      let kept = self.keep(Lock {
         id,
         turn,
         opened: false,
      })?;
      if let Some(typed) = typed {
         tell(&target, typed);
      } else {
         platform.answer_lock(id, "", LockMood::Quiet);
      }
      Ok(kept)
   }

   fn from_start(&mut self, face: Option<Face>) -> Result<(), Trouble> {
      let home = &crate::state().ok_or(Trouble::OtherSystem)?.home;
      let face = face.map(|face| self.face(face)).transpose()?;
      remember(home, &self.plugin.name, face).map_err(|err| {
         log::warn!("lock screen: {FILE}: {err}");
         Trouble::Failed
      })
   }

   fn is_waiting(&mut self) -> bool {
      lock(&SCREEN).as_ref().is_some_and(|screen| {
         screen.plugin == self.plugin.name && matches!(screen.holder, Holder::Nobody { .. })
      })
   }
}

impl HostLock for Guest {
   fn answer(&mut self, screen: Resource<Lock>, text: String, mood: Mood) {
      let Ok(screen) = self.table.get(&screen) else {
         return;
      };
      if let Some(platform) = crate::platform() {
         platform.answer_lock(screen.id, &clipped(&text), mood.into());
      }
   }

   fn drop(&mut self, screen: Resource<Lock>) -> wasmtime::Result<()> {
      self.table.get_mut(&screen)?.opened = true;
      self.release(screen)
   }
}

impl Guest {
   fn face(&self, face: Face) -> Result<LockFace, Trouble> {
      let picture = match face.picture {
         Some(name) if !valid_name(&name) => return Err(Trouble::Invalid),
         name => name.map(|name| self.plugin.files().join(name)),
      };
      Ok(LockFace {
         title: clipped(&face.title),
         line: clipped(&face.line),
         hint: clipped(&face.hint),
         button: clipped(&face.button),
         note: clipped(&face.note),
         picture,
      })
   }
}

impl From<Mood> for LockMood {
   fn from(mood: Mood) -> Self {
      match mood {
         Mood::Quiet => Self::Quiet,
         Mood::Busy => Self::Busy,
         Mood::Wrong => Self::Wrong,
         Mood::Wait => Self::Wait,
      }
   }
}

fn clipped(text: &str) -> String {
   text.chars().take(MOST_TEXT).collect()
}

fn with_screen<T>(id: u64, change: impl FnOnce(&mut Screen) -> T) -> Option<T> {
   let mut screen = lock(&SCREEN);
   screen.as_mut().filter(|screen| screen.id == id).map(change)
}

fn tell(target: &Target, text: String) {
   if let Some((session, tag)) = target.reach() {
      touched(&session, tag, Touch::Entered(text));
   }
}

fn open(id: u64) {
   {
      let mut screen = lock(&SCREEN);
      if screen.as_ref().is_some_and(|screen| screen.id == id) {
         *screen = None;
      }
   }
   if let Some(platform) = crate::platform() {
      platform.open_lock(id);
   }
}

pub fn entered(id: u64, text: String) {
   let target = with_screen(id, |screen| {
      match &mut screen.holder {
         Holder::Nobody { typed, .. } => {
            *typed = Some(text.clone());
            None
         },
         Holder::Plugin { target, .. } => Some(target.clone()),
      }
   });
   if let Some(target) = target.flatten() {
      tell(&target, text);
   }
}

fn remember(home: &Path, plugin: &str, face: Option<LockFace>) -> io::Result<()> {
   let path = home.join(FILE);
   if let Some(face) = face {
      let whole = serde_json::to_vec(&Remembered {
         plugin: plugin.to_owned(),
         face,
      })?;
      return whole_file::write_only_changes(&path, &whole);
   }
   match remembered(home) {
      Some(there) if there.plugin == plugin => fs::remove_file(&path),
      _ => Ok(()),
   }
}

pub fn forget(plugin: &str) {
   let Some(state) = crate::state() else {
      return;
   };
   if let Err(err) = remember(&state.home, plugin, None) {
      log::warn!("lock screen: {FILE}: {err}");
   }
}

fn remembered(home: &Path) -> Option<Remembered> {
   let saved = whole_file::if_present(fs::read(home.join(FILE))).unwrap_or_else(|err| {
      log::warn!("lock screen: {FILE}: {err}");
      None
   })?;
   serde_json::from_slice(&saved)
      .inspect_err(|err| log::warn!("lock screen: {FILE}: {err}"))
      .ok()
}

pub fn before_plugins(home: &Path) {
   let Some((there, platform)) = remembered(home).zip(crate::platform()) else {
      return;
   };
   if crate::safe_mode() || !starts(home, &there.plugin) {
      log::info!(
         "lock screen: {} doesn't start, so nothing is locked",
         there.plugin
      );
      return;
   }
   let id = next_id();
   *lock(&SCREEN) = Some(Screen {
      id,
      plugin: there.plugin,
      holder: Holder::nobody(Stage::BeforePlugins),
   });
   if let Err(refused) = platform.show_lock(id, &there.face) {
      log::warn!("lock screen: it can't be shown at the start: {refused:?}");
      open(id);
      return;
   }
   wait_for_the_plugin(id);
}

pub fn after_plugins() {
   let mut screen = lock(&SCREEN);
   if let Some(Holder::Nobody { stage, since, .. }) = screen.as_mut().map(|there| &mut there.holder)
   {
      *stage = Stage::PluginsRun;
      *since = Instant::now();
   }
}

fn wait_for_the_plugin(id: u64) {
   let spawned = thread::Builder::new()
      .name("velacord-lock-wait".to_owned())
      .spawn(move || {
         while waits(id) {
            thread::sleep(LOOK_AGAIN);
         }
      });
   if let Err(err) = spawned {
      log::warn!("lock screen: nothing can wait for the plugin: {err}");
      open(id);
   }
}

fn waits(id: u64) -> bool {
   let waiting = with_screen(id, |screen| {
      match screen.holder {
         Holder::Nobody { stage, since, .. } => {
            Some((stage, since.elapsed(), screen.plugin.clone()))
         },
         Holder::Plugin { .. } => None,
      }
   });
   let Some((stage, waited, plugin)) = waiting.flatten() else {
      return false;
   };
   let state = crate::plugin(&plugin).map_or(PluginStatus::Off, |facts| facts.state);
   match stage.next(waited, &state) {
      Next::Wait => return true,
      Next::Open => {
         log::warn!("lock screen: {plugin} doesn't hold it, so Discord is open again");
         open(id);
      },
      Next::GiveUp => {
         log::error!("lock screen: {plugin} stopped while Discord was locked");
         if let Some(platform) = crate::platform() {
            platform.answer_lock(id, LOST, LockMood::Lost);
         }
      },
   }
   false
}

#[cfg(test)]
mod tests {
   use std::{
      env,
      process,
   };

   use super::*;

   #[test]
   fn the_lock_never_stays_without_a_plugin_that_can_open_it() {
      let seconds = Duration::from_secs;
      let failed = PluginStatus::Failed("a trap".to_owned());
      let next = |stage: Stage, waited, plugin| stage.next(seconds(waited), plugin);
      assert_eq!(
         next(Stage::BeforePlugins, 80, &PluginStatus::Off),
         Next::Wait
      );
      assert_eq!(
         next(Stage::BeforePlugins, 90, &PluginStatus::On),
         Next::Open
      );
      assert_eq!(next(Stage::PluginsRun, 1, &PluginStatus::On), Next::Wait);
      assert_eq!(next(Stage::PluginsRun, 20, &PluginStatus::On), Next::Open);
      assert_eq!(next(Stage::PluginsRun, 0, &failed), Next::Open);
      assert_eq!(next(Stage::PluginsRun, 0, &PluginStatus::Off), Next::Open);
      assert_eq!(next(Stage::Left, 1, &PluginStatus::Off), Next::Wait);
      assert_eq!(next(Stage::Left, 3, &PluginStatus::Off), Next::Open);
      assert_eq!(next(Stage::Left, 40, &PluginStatus::On), Next::Wait);
      assert_eq!(next(Stage::Left, 45, &PluginStatus::On), Next::GiveUp);
      assert_eq!(next(Stage::Left, 0, &failed), Next::GiveUp);
   }

   #[test]
   fn only_the_plugin_itself_forgets_its_lock() {
      let home = env::temp_dir().join(format!("velacord-lock-{}", process::id()));
      let face = LockFace {
         title: "Locked".to_owned(),
         picture: Some(home.join("own.png")),
         ..LockFace::default()
      };
      assert!(remembered(&home).is_none());
      remember(&home, "one", Some(face.clone())).unwrap();
      remember(&home, "two", None).unwrap();
      let there = remembered(&home).unwrap();
      assert_eq!((there.plugin.as_str(), &there.face), ("one", &face));
      remember(&home, "one", None).unwrap();
      assert!(remembered(&home).is_none());
      whole_file::replace(&home.join(FILE), b"{broken").unwrap();
      assert!(remembered(&home).is_none());
      fs::remove_dir_all(&home).unwrap();
   }
}
