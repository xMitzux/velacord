mod actions;
mod batch;
mod cards;
mod code;
mod console;
mod pages;
mod plugin;
mod render;
mod rows;
pub mod theme;
mod themes;
mod tree;
#[cfg(target_os = "android")] mod updater;

use std::{
   collections::{
      HashMap,
      HashSet,
   },
   sync::{
      LazyLock,
      Mutex,
      MutexGuard,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         Ordering,
      },
      mpsc::{
         self,
         Sender,
      },
   },
   thread,
};

use phoenix_runtime::PluginInfo;
use phoenix_ui_mobile::{
   Op,
   Props,
   encode,
};

use crate::{
   bridge::{
      self,
      Action,
      Sink,
   },
   settings::{
      actions::act,
      batch::{
         filter_dispatch,
         rewrite_ops,
      },
      tree::{
         SlotPool,
         Tree,
      },
   },
};

pub use rows::is_radius;

const FIRST_ID: i32 = 0x5000_0000;
const SLOT_END: i32 = 1 << 16;
const TITLE: &str = "Velacord";
const ICON_PLUGIN: &str = "res://ic_mana_puzzle_piece_plus";
pub const ICON_CHECK: &str = "res://ic_mana_checkmark_large";
const ICON_RELOAD: &str = "res://ic_mana_puzzle_piece_retry";
const ICON_UNINSTALL: &str = "res://ic_mana_puzzle_piece_minus";
const ICON_CONSOLE: &str = "res://ic_mana_angle_brackets";
const ICON_FILE: &str = "res://ic_mana_image_file_up";
const ICON_THEMES: &str = "res://ic_mana_paintbrush_thick";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
   OpenMain,
   OpenConsole,
   OpenInstall,
   OpenPlugin(usize),
   EditCode(usize),
   SaveCode(usize),
   PickFile,
   Listed(usize),
   Toggle(usize),
   Reload(usize),
   Uninstall(usize),
   Setting(usize, usize),
   Choose(usize, usize, usize),
   CheckUpdates,
   ApplyUpdate,
   OpenSite,
   OpenDiscordUpdate,
   StartDiscordUpdate,
   Measure,
   OpenThemes,
   OpenTheme(usize),
   ToggleTheme(usize),
   DeleteTheme(usize),
   ThemeParam(usize, usize, usize),
   PickTheme,
   ToggleStaff,
   ToggleRemoteShell,
   ToggleChannel,
   Back,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PageKind {
   Main,
   Console,
   Install,
   Plugin(usize),
   Code(usize),
   DiscordUpdate,
   Themes,
   Theme(usize),
}

enum Job {
   Press(Press),
   NavigateTo(usize),
   Draft(Field, String),
   Submit(Field),
   Log,
   Picked(crate::picker::Picked),
   PickedTheme(crate::picker::Picked),
   Refresh,
   ThemeChanged,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Field {
   Eval,
   Install,
   ThemeUrl,
   ThemeParam(usize, usize),
   Setting(usize, usize),
   Code(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
   Input(Field),
   Log,
}

struct Entry {
   root: i32,
   ids:  Vec<i32>,
}

struct Page {
   root:     i32,
   ids:      Vec<i32>,
   kind:     PageKind,
   content:  i32,
   sections: Vec<i32>,
   slots:    Vec<(i32, Slot)>,
   trees:    Vec<Tree>,
}

struct Screen {
   list:      i32,
   rows:      Option<Rows>,
   navigator: Option<Navigator>,
   header:    Option<Props>,
   stack:     Vec<Page>,
}

struct Rows {
   rust:   Vec<i32>,
   search: Option<i32>,
   entry:  Entry,
}

struct Navigator {
   id:         i32,
   rust_pages: Option<Vec<i32>>,
}

impl Screen {
   fn navigator_id(&self) -> Option<i32> {
      self.navigator.as_ref().map(|navigator| navigator.id)
   }

   fn rust_pages(&self) -> Option<&[i32]> {
      self.navigator.as_ref()?.rust_pages.as_deref()
   }
}

struct Settings {
   next_id:        i32,
   slots:          SlotPool,
   motion:         Vec<i32>,
   navigators:     HashSet<i32>,
   screen:         Option<Screen>,
   handlers:       HashMap<i32, Press>,
   plugins:        Vec<PluginInfo>,
   drafts:         HashMap<Field, String>,
   log_rows:       HashMap<i32, Vec<i32>>,
   force_seq:      i64,
   install_status: Option<(String, i64)>,
   theme_status:   Option<(String, i64)>,
   installing:     Vec<String>,
}

static SETTINGS: LazyLock<Mutex<Settings>> = LazyLock::new(|| {
   Mutex::new(Settings {
      next_id:        FIRST_ID,
      slots:          SlotPool {
         next:  SLOT_END,
         free:  Vec::new(),
         owned: HashMap::new(),
      },
      motion:         Vec::new(),
      navigators:     HashSet::new(),
      screen:         None,
      handlers:       HashMap::new(),
      plugins:        Vec::new(),
      drafts:         HashMap::new(),
      log_rows:       HashMap::new(),
      force_seq:      1 << 40,
      install_status: None,
      theme_status:   None,
      installing:     Vec::new(),
   })
});

static WORKER: OnceLock<Sender<Job>> = OnceLock::new();
static LOG_QUEUED: AtomicBool = AtomicBool::new(false);

fn settings() -> MutexGuard<'static, Settings> {
   SETTINGS.lock().unwrap_or_else(PoisonError::into_inner)
}

struct SettingsSink;

impl Sink for SettingsSink {
   fn ops(&self, batch: &[u8]) -> Action {
      rewrite_ops(batch)
   }

   fn dispatch(&self, frame: &[u8]) -> Action {
      filter_dispatch(frame)
   }
}

pub fn start() {
   let (sender, receiver) = mpsc::channel::<Job>();
   if WORKER.set(sender).is_err() {
      log::warn!("settings: already started");
      return;
   }
   bridge::install(Box::new(SettingsSink));
   thread::spawn(move || {
      for job in receiver {
         act(&job);
         let plugins = matches!(
            job,
            Job::Press(_) | Job::Submit(_) | Job::Picked(_) | Job::PickedTheme(_) | Job::Refresh
         )
         .then(phoenix_runtime::plugins);
         let ops = {
            let mut state = settings();
            if let Some(plugins) = plugins {
               let old = state
                  .plugins
                  .iter()
                  .map(|plugin| plugin.name.clone())
                  .collect::<Vec<_>>();
               state.plugins = plugins;
               let names = state
                  .plugins
                  .iter()
                  .map(|plugin| plugin.name.clone())
                  .collect::<Vec<_>>();
               state.drafts.retain(|field, _| {
                  match *field {
                     Field::Eval | Field::Install | Field::ThemeUrl | Field::ThemeParam(..) => true,
                     Field::Setting(index, _) | Field::Code(index) => {
                        old.get(index)
                           .is_some_and(|name| names.get(index).is_some_and(|new| new == name))
                     },
                  }
               });
            }
            let mut ops = state.run(job);
            if !state.motion.is_empty() {
               ops.push(Op::Motion {
                  words: std::mem::take(&mut state.motion),
               });
            }
            ops
         };
         if !ops.is_empty() && !bridge::apply_ops(&encode(&ops)) {
            log::warn!("settings: the UI update did not apply");
         }
      }
   });
   #[cfg(target_os = "android")]
   thread::spawn(|| {
      phoenix_runtime::update::check_and_notify();
      crate::discord_update::check();
   });
   #[cfg(not(target_os = "android"))]
   phoenix_runtime::update::check();
}

#[cfg(target_os = "android")]
fn open_discord_update() {
   if let Some(worker) = WORKER.get() {
      let _ = worker.send(Job::Press(Press::OpenMain));
      let _ = worker.send(Job::Press(Press::OpenDiscordUpdate));
   }
}

pub fn refresh() {
   if let Some(worker) = WORKER.get() {
      let _ = worker.send(Job::Refresh);
   }
}

pub fn log_changed() {
   if LOG_QUEUED.swap(true, Ordering::Relaxed) {
      return;
   }
   if let Some(worker) = WORKER.get()
      && worker.send(Job::Log).is_err()
   {
      LOG_QUEUED.store(false, Ordering::Relaxed);
   }
}

pub fn picked(picked: crate::picker::Picked) {
   send(Job::Picked(picked));
}

pub fn picked_theme(picked: crate::picker::Picked) {
   send(Job::PickedTheme(picked));
}

fn send(job: Job) {
   if let Some(worker) = WORKER.get()
      && worker.send(job).is_err()
   {
      log::warn!("settings: the worker stopped");
   }
}
