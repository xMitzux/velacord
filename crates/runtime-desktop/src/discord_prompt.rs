use std::{
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::update;

use crate::{
   discord_pins::{
      VELACORD,
      once_per_pin,
   },
   discord_update::{
      self,
      DiscordRelease,
      State,
   },
   modal::{
      self,
      ChoiceRow,
      DialogSection,
   },
   notices::{
      self,
      Notice,
   },
   switches::Flag,
};

const ASKED: &str = "discord-update.asked";
const UPDATER: &str = "User Settings -> Velacord -> Updater";
const WINDOW_TIME: Duration = Duration::from_mins(1);
const WINDOW_PAUSE: Duration = Duration::from_millis(250);
const ANSWER_TIME: Duration = Duration::from_hours(24);

static FOLLOWED: Flag = Flag::off();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
   Pressed(usize),
   Closed,
   NotShown,
}

pub fn ask(title: &str, body: &str, buttons: &[&str]) -> Answer {
   if !window_opens() {
      return Answer::NotShown;
   }
   let text = DialogSection::Text {
      title: None,
      text:  body.to_owned(),
   };
   let option = |label: &&str| {
      ChoiceRow {
         label:  (*label).to_owned(),
         danger: false,
      }
   };
   let options = buttons.iter().map(option).collect();
   let choice = modal::open_choice(title.to_owned(), Some(text), options);
   let Some(pressed) = choice.wait(ANSWER_TIME) else {
      modal::dismiss_choice(&choice);
      return Answer::Closed;
   };
   usize::try_from(pressed).map_or(Answer::Closed, Answer::Pressed)
}

fn window_opens() -> bool {
   let end = Instant::now() + WINDOW_TIME;
   loop {
      if modal::hooked() && modal::window_seen() {
         return true;
      }
      if Instant::now() >= end {
         return false;
      }
      thread::sleep(WINDOW_PAUSE);
   }
}

pub fn follow() {
   FOLLOWED.turn(true);
}

pub fn fetch(new_discord: DiscordRelease) {
   let version = &new_discord.version;
   log::info!("discord update: downloading Discord {version} for Velacord");
   follow();
   if !discord_update::download_release(new_discord) {
      FOLLOWED.turn(false);
   }
}

pub fn offer(new_discord: &DiscordRelease) {
   let version = &new_discord.version;
   if !window_opens() || !once_per_pin(ASKED, version) {
      return;
   }
   let title = format!("Discord update for Velacord {VELACORD}");
   let body = format!(
      "Discord {version} is ready to download ({:.0} MB). Velacord is tested with this build, and \
       the next restart installs it.",
      new_discord.mb()
   );
   match ask(&title, &body, &["Download", "Later"]) {
      Answer::Pressed(0) => {
         follow();
         discord_update::download();
         tell(
            &format!("Downloading Discord {version}"),
            &format!("Its progress shows in {UPDATER}."),
         );
      },
      Answer::NotShown => tell(&title, &format!("{body} Download it from {UPDATER}.")),
      Answer::Pressed(_) | Answer::Closed => {},
   }
}

pub fn changed(state: &State) {
   let ended = matches!(
      state,
      State::Ready(_) | State::Failed(_) | State::Available(_)
   );
   if !ended || !FOLLOWED.turn(false) {
      return;
   }
   match state {
      State::Ready(label) => {
         let title = format!("{label} is ready");
         thread::spawn(move || offer_restart(&title));
      },
      State::Failed(why) => tell("Discord update failed", why),
      _ => {},
   }
}

fn offer_restart(title: &str) {
   let with_velacord = update::found().is_some_and(|found| found.loader.is_some());
   let body = if with_velacord {
      "Restart Discord to install it with the Velacord update. Later installs both the next time \
       Discord starts."
   } else {
      "Restart Discord to install it. Later installs it the next time Discord starts."
   };
   match ask(title, body, &["Restart", "Later"]) {
      Answer::Pressed(0) => discord_update::restart(),
      Answer::NotShown => {
         tell(
            title,
            &format!("Restart Discord from {UPDATER} to install it."),
         );
      },
      Answer::Pressed(_) | Answer::Closed => {},
   }
}

fn tell(title: &str, body: &str) {
   let mut notice = Notice::plain("Velacord", title, Some(body));
   notice.stays_for = None;
   if notices::show(notice).is_none() {
      phoenix_ui_desktop::notify(title, Some(body));
   }
}
