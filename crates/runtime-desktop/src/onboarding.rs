use std::{
   sync::{
      Arc,
      atomic::{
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
      StarterConfig,
   },
   health,
   modal::{
      self,
      DialogButton,
      DialogSection,
      PageDialogSpec,
   },
   recovery,
   switches::Flag,
};

const LOOK_EVERY: Duration = Duration::from_millis(250);
const FOR_A_WINDOW: Duration = Duration::from_secs(12);
const ENOUGH_FRAMES: u64 = 600;
const ENOUGH_TIME: Duration = Duration::from_secs(5);
const TOO_LONG: Duration = Duration::from_mins(10);

static WELCOME: AtomicU64 = AtomicU64::new(0);
static ANSWERED: Flag = Flag::off();

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
   Shown,
   Missing,
   Unknown,
}

fn outcome(shown: bool, frames: u64, waited: Duration) -> Option<Outcome> {
   if shown {
      Some(Outcome::Shown)
   } else if frames >= ENOUGH_FRAMES && waited >= ENOUGH_TIME {
      Some(Outcome::Missing)
   } else {
      (waited > TOO_LONG).then_some(Outcome::Unknown)
   }
}

pub fn start() {
   let thread = thread::Builder::new().name("velacord-onboarding".to_owned());
   if let Err(err) = thread.spawn(welcome) {
      log::warn!("onboarding: {err}");
   }
}

fn wait_for_a_window() {
   while !discord::signed_in() {
      thread::sleep(LOOK_EVERY);
   }
   let signed_in = Instant::now();
   while signed_in.elapsed() < FOR_A_WINDOW && !modal::window_seen() {
      thread::sleep(LOOK_EVERY);
   }
}

fn welcome() {
   if modal::hooked() {
      wait_for_a_window();
   }
   show();
   let (since, before) = (Instant::now(), modal::frames());
   let (outcome, frames) = loop {
      thread::sleep(LOOK_EVERY);
      let frames = modal::frames().saturating_sub(before);
      if let Some(outcome) = outcome(
         modal::rendered() || ANSWERED.is_on(),
         frames,
         since.elapsed(),
      ) {
         break (outcome, frames);
      }
   };
   match outcome {
      Outcome::Shown => log::info!("onboarding: welcome page shown after {frames} frames"),
      Outcome::Unknown => {
         log::info!(
            "onboarding: only {frames} frames drawn, too few to check the welcome page, it stays \
             open"
         );
      },
      Outcome::Missing => {
         log::warn!("onboarding: {frames} frames drawn without the welcome page");
         close();
         health::critical("modal", Err("hook installed but did not render".to_owned()));
         recovery::start();
      },
   }
}

fn show() {
   WELCOME.store(
      modal::open_page_closing(page(), Some(Arc::new(answered))),
      Ordering::Release,
   );
}

fn close() {
   modal::close_page(WELCOME.load(Ordering::Acquire));
}

fn answered() {
   ANSWERED.turn(true);
   config::update(|config| config.welcomed = true);
   config::save_or_report();
}

fn switch(
   name: &str,
   [label, description]: [&str; 2],
   checked: bool,
   set: fn(&mut StarterConfig, bool),
) -> DialogSection {
   let on_toggle = move |on| {
      config::update(|config| set(config, on));
      if !modal::replace_page(WELCOME.load(Ordering::Acquire), page()) {
         close();
         show();
      }
   };
   DialogSection::Switch {
      id: format!("velacord-onboard-{name}"),
      label: label.to_owned(),
      description: Some(description.to_owned()),
      checked,
      on_toggle: Arc::new(on_toggle),
   }
}

fn page() -> PageDialogSpec {
   let now = config::load();
   let intro = "Velacord is running inside Discord. Choose how it starts; you can change this any \
                time in Discord's settings under Velacord.";
   let done = DialogButton {
      on_press: Arc::new(|| {
         close();
         answered();
      }),
      primary:  true,
      danger:   false,
      label:    "Save & Continue".to_owned(),
   };
   let sections = vec![
      DialogSection::Text {
         title: None,
         text:  intro.to_owned(),
      },
      switch(
         "auto-start",
         [
            "Start Velacord on login",
            "Open Discord with Velacord when you sign in to your computer.",
         ],
         now.auto_start,
         |config, on| config.auto_start = on,
      ),
      switch(
         "auto-update",
         [
            "Auto-update Velacord on launch",
            "Download the newest Velacord loader each time the launcher starts Discord.",
         ],
         now.auto_update,
         |config, on| config.auto_update = on,
      ),
      DialogSection::Buttons {
         title:   None,
         buttons: vec![done],
      },
   ];
   PageDialogSpec {
      title: "Welcome to Velacord".to_owned(),
      sections,
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_missing_page_needs_both_frames_and_time() {
      let second = Duration::from_secs(1);
      assert_eq!(outcome(true, 0, Duration::ZERO), Some(Outcome::Shown));
      assert_eq!(outcome(false, 600, second), None);
      assert_eq!(outcome(false, 599, second * 60), None);
      assert_eq!(outcome(false, 600, second * 5), Some(Outcome::Missing));
      assert_eq!(outcome(false, 10, second * 601), Some(Outcome::Unknown));
   }
}
