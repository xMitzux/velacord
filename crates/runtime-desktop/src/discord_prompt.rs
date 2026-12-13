use std::{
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

use crate::{
   discord_pins::{
      VELACORD,
      once_per_pin,
   },
   discord_update::{
      self,
      Distro,
      State,
      mb,
   },
   modal::{
      self,
      ChoiceOption,
      ModalSection,
   },
   notices::{
      self,
      Notice,
   },
};

const PROMPTED: &str = "discord-update.asked";
const WHERE: &str = "User Settings -> Velacord -> Updater";
const WINDOW_WAIT: Duration = Duration::from_secs(60);
const ANSWER_WAIT: Duration = Duration::from_hours(24);

static FOLLOWING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
   Pressed(usize),
   Closed,
   NotShown,
}

fn window_ready() -> bool {
   let until = Instant::now() + WINDOW_WAIT;
   while !(modal::hooked() && modal::window_seen()) {
      if Instant::now() >= until {
         return false;
      }
      thread::sleep(Duration::from_millis(250));
   }
   true
}

pub fn ask(title: &str, body: &str, buttons: &[&str]) -> Answer {
   if !window_ready() {
      return Answer::NotShown;
   }
   let choice = modal::open_choice(
      title.to_owned(),
      Some(ModalSection::Text {
         title: None,
         text:  body.to_owned(),
      }),
      buttons
         .iter()
         .map(|label| {
            ChoiceOption {
               label:  (*label).to_owned(),
               danger: false,
            }
         })
         .collect(),
   );
   let Some(index) = choice.wait(ANSWER_WAIT) else {
      modal::dismiss_choice(&choice);
      return Answer::Closed;
   };
   usize::try_from(index).map_or(Answer::Closed, Answer::Pressed)
}

pub fn follow() {
   FOLLOWING.store(true, Ordering::Relaxed);
}

pub fn fetch(distro: Distro) {
   log::info!(
      "discord update: downloading Discord {} for Velacord",
      distro.version
   );
   follow();
   if !discord_update::download_distro(distro) {
      FOLLOWING.store(false, Ordering::Relaxed);
   }
}

pub fn offer(distro: &Distro) {
   let title = format!("Discord update for Velacord {VELACORD}");
   let body = format!(
      "Discord {} is ready to download ({:.0} MB). Velacord is tested with this build, and the \
       next restart installs it.",
      distro.version,
      mb(distro.size)
   );
   if !window_ready() || !once_per_pin(PROMPTED, &distro.version) {
      return;
   }
   match ask(&title, &body, &["Download", "Later"]) {
      Answer::Pressed(0) => {
         follow();
         discord_update::download();
         banner(
            &format!("Downloading Discord {}", distro.version),
            &format!("Its progress shows in {WHERE}."),
         );
      },
      Answer::NotShown => banner(&title, &format!("{body} Download it from {WHERE}.")),
      Answer::Pressed(_) | Answer::Closed => {},
   }
}

pub fn changed(state: &State) {
   if !FOLLOWING.load(Ordering::Relaxed) {
      return;
   }
   match state {
      State::Ready(label) => {
         FOLLOWING.store(false, Ordering::Relaxed);
         let title = format!("{label} is ready");
         thread::spawn(move || {
            let body =
               if phoenix_runtime::update::found().is_some_and(|found| found.loader.is_some()) {
                  "Restart Discord to install it with the Velacord update. Later installs both the \
                   next time Discord starts."
               } else {
                  "Restart Discord to install it. Later installs it the next time Discord starts."
               };
            match ask(&title, body, &["Restart", "Later"]) {
               Answer::Pressed(0) => discord_update::restart(),
               Answer::NotShown => {
                  banner(&title, &format!("Restart Discord from {WHERE} to install it."));
               },
               Answer::Pressed(_) | Answer::Closed => {},
            }
         });
      },
      State::Failed(err) => {
         FOLLOWING.store(false, Ordering::Relaxed);
         banner("Discord update failed", err);
      },
      State::Available(_) => FOLLOWING.store(false, Ordering::Relaxed),
      _ => {},
   }
}

fn banner(title: &str, body: &str) {
   let notice = Notice {
      duration: None,
      ..Notice::plain("Velacord", title, Some(body))
   };
   if notices::show(notice).is_none() {
      phoenix_ui_desktop::notify(title, Some(body));
   }
}
