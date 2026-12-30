use std::{
   thread,
   time::Duration,
};

use phoenix_runtime::update;

use crate::{
   modal::{
      self,
      ChoiceRow,
      DialogSection,
   },
   notices::{
      self,
      Notice,
   },
   own_discord::{
      self,
      DiscordRelease,
      State,
   },
   switches::Flag,
   tested_builds::{
      VELACORD,
      first_time_for_pin,
   },
   threads,
};

const ASKED: &str = "discord-update.asked";
const UPDATER: &str = "the Updater page in Velacord's settings";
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
   let rows = buttons.iter().map(|&label| {
      ChoiceRow {
         label:  label.to_owned(),
         danger: false,
      }
   });
   let text = DialogSection::Text {
      title: None,
      text:  body.to_owned(),
   };
   let pressed = modal::ask(title.to_owned(), Some(text), rows.collect(), ANSWER_TIME);
   usize::try_from(pressed).map_or(Answer::Closed, Answer::Pressed)
}

fn act_or_wait(title: &str, body: &str, act: (&str, impl FnOnce()), unseen: &str) {
   match ask(title, body, &[act.0, "Later"]) {
      Answer::Pressed(0) => (act.1)(),
      Answer::NotShown => tell(title, unseen),
      Answer::Pressed(_) | Answer::Closed => {},
   }
}

fn window_opens() -> bool {
   let seen = || (modal::hooked() && modal::saw_window()).then_some(());
   threads::wait_for(WINDOW_TIME, WINDOW_PAUSE, seen).is_some()
}

pub fn follow() {
   FOLLOWED.turn(true);
}

pub fn fetch(new_discord: DiscordRelease) {
   let version = &new_discord.version;
   log::info!("fetching Discord {version}, the build Velacord wants");
   follow();
   if !own_discord::download_release(new_discord) {
      FOLLOWED.turn(false);
   }
}

pub fn offer(new_discord: &DiscordRelease) {
   let version = &new_discord.version;
   if !window_opens() || !first_time_for_pin(ASKED, version) {
      return;
   }
   let title = format!("A new Discord for Velacord {VELACORD}");
   let body = format!(
      "You can download Discord {version} ({:.0} MB). Velacord was tried with it, and a restart \
       puts it in place.",
      new_discord.mb()
   );
   let download = || {
      follow();
      own_discord::download();
      let title = format!("Getting Discord {version}");
      tell(&title, &format!("You can watch it on {UPDATER}."));
   };
   let unseen = format!("{body} Get it on {UPDATER}.");
   act_or_wait(&title, &body, ("Download", download), &unseen);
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
         let title = format!("{label} can be installed now");
         thread::spawn(move || propose_restart(&title));
      },
      State::Failed(why) => tell("Discord couldn't be updated", why),
      _ => {},
   }
}

fn propose_restart(title: &str) {
   let with_velacord = update::found().is_some_and(|found| found.loader.is_some());
   let (together, what) = if with_velacord {
      (" with the Velacord update", "both")
   } else {
      ("", "it")
   };
   let body = format!(
      "A restart installs it{together}. Later leaves {what} for the next time you open Discord."
   );
   let unseen = format!("To install it, restart on {UPDATER}.");
   act_or_wait(title, &body, ("Restart", own_discord::restart), &unseen);
}

fn tell(title: &str, body: &str) {
   let mut notice = Notice::plain("Velacord", title, Some(body));
   notice.stays_for = None;
   if notices::show(notice).is_none() {
      phoenix_ui_desktop::notify(title, Some(body));
   }
}
