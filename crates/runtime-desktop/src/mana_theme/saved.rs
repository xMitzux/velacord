use std::{
   fs,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Condvar,
      Mutex,
      PoisonError,
   },
   thread,
   time::{
      Duration,
      SystemTime,
   },
};

use phoenix_themes::{
   Picked,
   ThemeConfig,
   ThemeSpec,
   load_active_spec,
   load_config,
   read_contained_theme,
   save_config,
   valid_theme_file,
};

use super::{
   STATE,
   State,
   colors::Look,
   request_apply,
};
use crate::{
   detour::guarded,
   switches::{
      Flag,
      locked,
   },
};

const CONFIG: &str = "themes.json";
const NO_HOME: &str = "velacord home directory is not initialized";
const TRIES: usize = 3;

static HIDDEN: Flag = Flag::off();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
   changed: SystemTime,
   len:     u64,
}

impl Stamp {
   fn of(folder: &Path, file: &str) -> Option<Self> {
      if !valid_theme_file(file) {
         return None;
      }
      let path = fs::canonicalize(folder.join(file)).ok()?;
      let about = fs::metadata(&path).ok()?;
      let inside = path.starts_with(fs::canonicalize(folder).ok()?);
      (inside && about.is_file()).then_some(Self {
         changed: about.modified().ok()?,
         len:     about.len(),
      })
   }
}

#[derive(Clone, Debug)]
pub struct Watched {
   folder: PathBuf,
   file:   String,
   shown:  Option<Stamp>,
   newer:  Option<Stamp>,
}

impl Watched {
   fn new(folder: PathBuf, file: &str, shown: Option<Stamp>) -> Option<Self> {
      valid_theme_file(file).then(|| {
         Self {
            folder,
            file: file.to_owned(),
            shown,
            newer: None,
         }
      })
   }

   const fn is_now(&mut self, stamp: Option<Stamp>) {
      self.shown = stamp;
      self.newer = None;
   }
}

#[derive(Default)]
struct Choice {
   look: Option<Look>,
   file: Option<Watched>,
}

impl Choice {
   fn saved(home: &Path, config: &ThemeConfig) -> Self {
      let folder = home.join("themes");
      let shown = config
         .active
         .as_deref()
         .map(|file| (file, Stamp::of(&folder, file)));
      let look = load_active_spec(&folder, config).and_then(|spec| Look::of(&spec));
      Self {
         look,
         file: shown.and_then(|(file, stamp)| Watched::new(folder, file, stamp)),
      }
   }
}

impl State {
   fn show(&mut self, choice: Choice, by_css: bool) {
      self.round += 1;
      self.by_css = by_css;
      self.wear(choice.look);
      self.watched = choice.file;
      if self.watched.is_some() {
         watch();
      }
   }
}

fn read(folder: &Path, file: &str) -> Result<(ThemeSpec, Option<Stamp>), String> {
   let stamp = Stamp::of(folder, file);
   let text = read_contained_theme(folder, file)?;
   if Stamp::of(folder, file) != stamp {
      Err(format!("theme {file} changed while reading"))
   } else if text.trim().is_empty() {
      Err(format!("theme {file} is empty"))
   } else {
      Ok((ThemeSpec::parse_file(file, &text)?, stamp))
   }
}

fn with_quick_css(spec: ThemeSpec, config: &ThemeConfig) -> ThemeSpec {
   let css = config.quick_css.as_str();
   if css.trim().is_empty() {
      spec
   } else {
      spec.merge(&ThemeSpec::parse_css(css))
   }
}

fn save() -> Result<(), String> {
   static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
   let _turn = locked(&ONE_AT_A_TIME);
   let (home, config) = snapshot();
   home.map_or(Ok(()), |home| {
      save_config(&home.join(CONFIG), &config).map_err(|err| format!("saving {CONFIG}: {err}"))
   })
}

fn snapshot() -> (Option<PathBuf>, ThemeConfig) {
   let state = locked(&STATE);
   (state.home.clone(), state.config.clone())
}

fn same_theme(now: &ThemeConfig, then: &ThemeConfig) -> bool {
   let same_picks = |file: &String| now.settings.get(file) == then.settings.get(file);
   now.active == then.active && then.active.as_ref().is_none_or(same_picks)
}

pub fn show_saved(shown: bool) -> bool {
   HIDDEN.turn(!shown)
}

pub fn saved_shown() -> bool {
   !HIDDEN.is_on()
}

pub fn load_persisted(home: &Path) {
   let config = load_config(&home.join(CONFIG));
   let mut choice = Choice::default();
   if saved_shown() {
      choice = Choice::saved(home, &config);
      if let (Some(file), None) = (&config.active, &choice.look) {
         log::warn!("mana theme: the saved theme {file} is missing or sets no known color");
      }
   }
   let mut state = locked(&STATE);
   state.home = Some(home.to_owned());
   state.config = config;
   state.show(choice, false);
   let drawn = state.base.is_some();
   drop(state);
   if drawn {
      request_apply();
   }
}

pub fn restore_persisted() {
   let (home, config) = snapshot();
   let choice = home
      .filter(|_| saved_shown())
      .map(|home| Choice::saved(&home, &config));
   let mut state = locked(&STATE);
   let choice = choice.filter(|_| saved_shown()).unwrap_or_default();
   state.show(choice, false);
   drop(state);
   request_apply();
}

#[must_use]
pub fn set_css(css: &str) -> bool {
   let look = Look::of(&ThemeSpec::parse_css(css));
   let active = look.is_some();
   locked(&STATE).show(Choice { look, file: None }, true);
   request_apply();
   active
}

pub fn apply_file(themes_dir: &Path, file: &str) -> Result<bool, String> {
   let (spec, stamp) = read(themes_dir, file)?;
   let mut state = locked(&STATE);
   let spec = spec.with_picked(state.config.picked(file));
   if !spec.is_active() {
      return Err(format!("theme {file} sets no supported tokens"));
   }
   let choice = Choice {
      look: Look::of(&with_quick_css(spec, &state.config)),
      file: Watched::new(themes_dir.to_owned(), file, stamp),
   };
   state.config.active = Some(file.to_owned());
   state.show(choice, false);
   drop(state);
   request_apply();
   save().map(|()| true)
}

pub fn forget_saved() {
   let forgotten = locked(&STATE).config.active.take();
   if forgotten.is_some()
      && let Err(err) = save()
   {
      log::warn!("mana theme: {err}");
   }
}

pub fn set_quick_css(css: &str) -> Result<(), String> {
   for _ in 0..TRIES {
      let (home, mut config) = snapshot();
      let home = home.ok_or(NO_HOME)?;
      css.clone_into(&mut config.quick_css);
      let choice = Choice::saved(&home, &config);
      let mut state = locked(&STATE);
      if state.home.as_ref() != Some(&home) || !same_theme(&state.config, &config) {
         continue;
      }
      state.config.quick_css = config.quick_css;
      let visible = !state.by_css && saved_shown();
      if visible {
         state.show(choice, false);
      }
      drop(state);
      if visible {
         request_apply();
      }
      return save().inspect_err(|err| log::warn!("mana theme: {err}"));
   }
   log::warn!("mana theme: the theme kept changing, the quick CSS isn't saved");
   Err("concurrent theme switch while saving quick CSS".to_owned())
}

#[must_use]
pub fn quick_css() -> String {
   locked(&STATE).config.quick_css.clone()
}

#[must_use]
pub fn active_file() -> Option<String> {
   locked(&STATE).config.active.clone()
}

#[must_use]
pub fn theme_settings(file: &str) -> Picked {
   locked(&STATE).config.picked(file)
}

pub fn set_theme_settings(file: &str, picked: Picked) -> Result<(), String> {
   let mut state = locked(&STATE);
   if state.home.is_none() {
      return Err(NO_HOME.to_owned());
   }
   if picked.is_empty() {
      state.config.settings.remove(file);
   } else {
      state.config.settings.insert(file.to_owned(), picked);
   }
   let worn = !state.by_css && state.config.active.as_deref() == Some(file);
   let visible = worn && state.look.as_ref().is_none_or(|look| look.params);
   drop(state);
   let shown = if visible && saved_shown() {
      show_settings()
   } else {
      Ok(())
   };
   save().and(shown)
}

fn show_settings() -> Result<(), String> {
   for _ in 0..TRIES {
      let (Some(home), config) = snapshot() else {
         return Ok(());
      };
      let Some(file) = config.active.as_deref() else {
         return Ok(());
      };
      let folder = home.join("themes");
      let (spec, stamp) = read(&folder, file)?;
      let spec = spec.with_picked(config.picked(file));
      let look = Look::of(&with_quick_css(spec, &config));
      let mut state = locked(&STATE);
      if state.by_css || !saved_shown() || state.config.active != config.active {
         return Ok(());
      }
      if state.config.quick_css != config.quick_css || !same_theme(&state.config, &config) {
         continue;
      }
      if state.look != look {
         let file = Watched::new(folder, file, stamp);
         state.show(Choice { look, file }, false);
         drop(state);
         request_apply();
      }
      return Ok(());
   }
   log::warn!("mana theme: theme settings kept changing while they were shown");
   Ok(())
}

pub fn worn_file() -> Option<(Watched, u64)> {
   let state = locked(&STATE);
   Some((state.watched.clone()?, state.round))
}

fn reload(watched: &Watched, round: u64) -> Result<bool, String> {
   let (spec, stamp) = read(&watched.folder, &watched.file)?;
   let (_, config) = snapshot();
   let spec = spec.with_picked(config.picked(&watched.file));
   let look = Look::of(&with_quick_css(spec, &config));
   let active = look.is_some();
   let mut state = locked(&STATE);
   if state.round != round {
      return Ok(false);
   }
   state.wear(look);
   if let Some(watched) = &mut state.watched {
      watched.is_now(stamp);
   }
   drop(state);
   request_apply();
   Ok(active)
}

pub fn reload_active() -> Result<Option<bool>, String> {
   worn_file()
      .map(|(watched, round)| reload(&watched, round))
      .transpose()
}

pub fn look_again(watched: &Watched, round: u64) {
   let now = Stamp::of(&watched.folder, &watched.file);
   if now.is_none() || now == watched.shown {
      return;
   }
   let settled = now == watched.newer;
   if settled {
      match reload(watched, round) {
         Ok(_) => return,
         Err(err) => {
            log::warn!("mana theme: {} stays as it was: {err}", watched.file);
         },
      }
   }
   let mut state = locked(&STATE);
   if state.round == round
      && let Some(watched) = &mut state.watched
   {
      if settled {
         watched.is_now(now);
      } else {
         watched.newer = now;
      }
   }
}

static CHANGED: Condvar = Condvar::new();

fn watch() {
   static RUNNING: Flag = Flag::off();
   CHANGED.notify_one();
   if RUNNING.turn(true) {
      let started = thread::Builder::new()
         .name("velacord-theme-watch".to_owned())
         .spawn(|| {
            loop {
               wait_and_look();
            }
         });
      if let Err(err) = started {
         RUNNING.turn(false);
         log::warn!("mana theme: no thread to watch the theme file: {err}");
      }
   }
}

fn wait_and_look() {
   const PAUSE: Duration = Duration::from_millis(600);
   let watching = CHANGED.wait_while(locked(&STATE), |state| state.watched.is_none());
   drop(CHANGED.wait_timeout(watching.unwrap_or_else(PoisonError::into_inner), PAUSE));
   if let Some((watched, round)) = worn_file() {
      guarded(|| look_again(&watched, round));
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   #[test]
   fn only_a_change_of_the_shown_theme_counts() {
      let config = |active: Option<&str>, file: &str, speed: u8| {
         ThemeConfig {
            active: active.map(str::to_owned),
            settings: [(file.to_owned(), [("speed".to_owned(), json!(speed))].into())].into(),
            ..ThemeConfig::default()
         }
      };
      let shown = Some("a.theme.css");
      let before = config(shown, "a.theme.css", 1);
      assert!(same_theme(&config(shown, "a.theme.css", 1), &before));
      assert!(!same_theme(&config(shown, "a.theme.css", 2), &before));
      assert!(!same_theme(&config(None, "a.theme.css", 1), &before));
      let other = |speed| config(shown, "b.theme.css", speed);
      assert!(same_theme(&other(2), &other(1)));
   }
}
