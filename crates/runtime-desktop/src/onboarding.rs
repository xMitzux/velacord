use std::{
   sync::{
      Arc,
      atomic::{
         AtomicBool,
         AtomicU64,
         Ordering,
      },
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::discord;

use crate::{
   config::{
      self,
      LauncherConfig,
   },
   modal::{
      self,
      ModalButton,
      ModalSection,
      PageModalSpec,
   },
};

const WINDOW_WAIT: Duration = Duration::from_secs(12);
const FRAMES_DRAWN: u64 = 600;
const RENDER_WAIT: Duration = Duration::from_secs(5);
const STEP: Duration = Duration::from_millis(250);
const GIVE_UP: Duration = Duration::from_secs(600);

static PAGE: AtomicU64 = AtomicU64::new(0);
static ANSWERED: AtomicBool = AtomicBool::new(false);

pub fn start() {
   let _ = thread::Builder::new()
      .name("velacord-onboarding".to_owned())
      .spawn(run);
}

fn run() {
   if modal::hooked() {
      while !discord::signed_in() {
         thread::sleep(Duration::from_millis(250));
      }
      let deadline = Instant::now() + WINDOW_WAIT;
      while !modal::window_seen() && Instant::now() < deadline {
         thread::sleep(Duration::from_millis(100));
      }
   }
   open();
   let first = modal::frames();
   let since = Instant::now();
   while !shown() && (modal::frames().saturating_sub(first) < FRAMES_DRAWN || since.elapsed() < RENDER_WAIT) {
      if since.elapsed() > GIVE_UP {
         log::info!("onboarding: Discord drew too few frames to check the welcome page, it stays open");
         return;
      }
      thread::sleep(STEP);
   }
   thread::sleep(STEP);
   if shown() {
      log::info!("onboarding: welcome page shown after {} frames", modal::frames().saturating_sub(first));
      return;
   }
   log::warn!(
      "onboarding: Discord drew {} frames without the welcome page",
      modal::frames().saturating_sub(first)
   );
   modal::close_page(PAGE.load(Ordering::Acquire));
   crate::health::critical("modal", Err("hook installed but did not render".to_owned()));
   crate::recovery::start();
}

fn shown() -> bool {
   modal::rendered() || ANSWERED.load(Ordering::Acquire)
}

fn open() {
   let id = modal::open_page_closing(spec(), Some(Arc::new(finish)));
   PAGE.store(id, Ordering::Release);
}

fn spec() -> PageModalSpec {
   let config = config::load();
   let switch =
      |id: &str, label: &str, description: &str, checked, set: fn(&mut LauncherConfig, bool)| {
         ModalSection::Switch {
            id: id.to_owned(),
            label: label.to_owned(),
            description: Some(description.to_owned()),
            checked,
            on_toggle: Arc::new(move |on| toggle(|config| set(config, on))),
         }
      };
   PageModalSpec {
      title:    "Welcome to Velacord".to_owned(),
      sections: vec![
         ModalSection::Text {
            title: None,
            text:  "Velacord is running inside Discord. Choose how it starts; you can change this \
                    any time in User Settings -> Velacord -> General."
               .to_owned(),
         },
         switch(
            "velacord-onboard-auto-start",
            "Start Velacord on login",
            "Open Discord with Velacord when you sign in to your computer.",
            config.auto_start,
            |config, on| config.auto_start = on,
         ),
         switch(
            "velacord-onboard-auto-update",
            "Auto-update Velacord on launch",
            "Download the newest Velacord loader each time the launcher starts Discord.",
            config.auto_update,
            |config, on| config.auto_update = on,
         ),
         ModalSection::Buttons {
            title:   None,
            buttons: vec![ModalButton {
               label:    "Save & Continue".to_owned(),
               danger:   false,
               primary:  true,
               on_press: Arc::new(|| {
                  modal::close_page(PAGE.load(Ordering::Acquire));
                  finish();
               }),
            }],
         },
      ],
   }
}

fn toggle(change: impl FnOnce(&mut LauncherConfig)) {
   config::update(change);
   if !modal::replace_page(PAGE.load(Ordering::Acquire), spec()) {
      modal::close_page(PAGE.load(Ordering::Acquire));
      open();
   }
}

fn finish() {
   ANSWERED.store(true, Ordering::Release);
   config::update(|config| config.onboarded = true);
   config::save_or_report();
}
