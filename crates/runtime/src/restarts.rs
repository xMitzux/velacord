use std::{
   collections::BTreeSet,
   mem,
   sync::Mutex,
   thread,
};

use crate::{
   ChoiceSpec,
   Platform,
   display::display_name,
   platform,
   plugin,
   shared::held,
};

static WAITING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub(crate) fn needs_restart(name: &str) {
   if plugin(name).is_some_and(|plugin| plugin.header.restart) {
      request_restart(name);
   }
}

pub fn request_restart(name: &str) {
   held(&WAITING).insert(name.to_owned());
}

pub fn cancel_restart(name: &str) {
   held(&WAITING).remove(name);
}

#[must_use]
pub fn restart_pending() -> Vec<String> {
   Vec::from_iter(held(&WAITING).clone())
}

pub fn offer_pending_restart() {
   let waiting = mem::take(&mut *held(&WAITING));
   let names = waiting
      .iter()
      .map(|name| display_name(name))
      .collect::<Vec<_>>();
   if let Some(platform) = platform()
      && !names.is_empty()
   {
      thread::spawn(move || offer(platform, &names.join(", ")));
   }
}

fn offer(platform: &dyn Platform, names: &str) {
   let message = format!("Your changes to {names} apply after Discord restarts.");
   let answers = ["Restart Now", "Later"].map(|answer| ChoiceSpec::new(answer, false));
   let answer = platform.choose(Some("Restart Discord?"), Some(&message), &answers);
   if let Ok(Some(0)) = answer
      && let Err(error) = platform.restart()
   {
      log::error!("restart for {names}: {error:?}");
   }
}
