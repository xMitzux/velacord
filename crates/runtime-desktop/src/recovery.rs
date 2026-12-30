mod install;

use std::{
   sync::atomic::{
      AtomicBool,
      Ordering,
   },
   thread,
};

#[cfg(target_os = "linux")]
pub use install::value_in_script;
pub use install::{
   does_place_loader,
   place_loader,
   renew_launcher,
};
use phoenix_runtime::update::{
   self,
   VERSION,
};
use phoenix_ui_desktop::{
   alert,
   confirm,
};

pub use crate::restart::restart;
use crate::{
   health::{
      self,
      Patch,
   },
   managed::{
      self,
      Loader,
   },
};

const TITLE: &str = "Velacord can't patch this Discord";

pub fn start() {
   static ASKED: AtomicBool = AtomicBool::new(false);

   if ASKED.swap(true, Ordering::AcqRel) {
      return;
   }
   let window = thread::Builder::new().name("velacord-recovery".to_owned());
   if let Err(err) = window.spawn(|| talk().unwrap_or_else(|last| alert(TITLE, &last))) {
      log::warn!("recovery: {err}");
   }
}

fn talk() -> Result<(), String> {
   let broken = format!(
      "Velacord {VERSION} could not patch this Discord build:\n\n{}",
      listed(&health::snapshot().worst_failures())
   );
   if let Loader::Development(path) = managed::loader() {
      let from = path
         .as_ref()
         .map_or_else(String::new, |path| format!(" ({})", path.display()));
      return Err(format!(
         "{broken}\n\nYou run a build of your own{from}, so Velacord leaves it alone. Build it \
          again from newer code, or open Discord with the installed launcher."
      ));
   }
   let question = format!(
      "{broken}\n\nDiscord has probably updated itself ahead of Velacord. Look for a new Velacord \
       now and install it?"
   );
   if !confirm(TITLE, &question) {
      log::info!("recovery: no update wanted");
      return Ok(());
   }

   let update = update::look_and_wait().map_err(|err| {
      log::info!("recovery: looking for an update: {err}");
      "Couldn't reach the Velacord update server right now.\n\nCheck your internet connection and \
       try again later from the Velacord tray menu."
         .to_owned()
   })?;
   let update = update.unwrap_or_default();
   let version = update.loader.as_deref().ok_or_else(|| {
      format!(
         "You already have the newest Velacord, {VERSION}. Discord has probably updated itself \
          before a Velacord for it was out.\n\nUntil then you can wait, or start Velacord with \
          --gate-only and use Discord without plugins."
      )
   })?;
   place_loader(version, &update).map_err(|err| {
      log::error!("recovery: {err}");
      format!("Velacord {version} couldn't be installed: {err}")
   })?;
   let left_out = update::lay_plugins_ready(version, &update);
   if !left_out.is_empty() {
      log::warn!(
         "recovery: these plugins aren't ready: {}",
         left_out.join("; ")
      );
   }
   renew_launcher();
   log::info!("recovery: Velacord {version} is in place, restarting now");
   restart().map_err(|err| {
      format!(
         "Velacord {version} is in place, but Discord didn't restart ({err}). Quit it and open \
          Velacord once more."
      )
   })
}

fn listed(failed: &[Patch]) -> String {
   let line = |patch: &Patch| {
      let why = patch.error.as_deref().unwrap_or("failed");
      format!("- {}: {why}", patch.name)
   };
   let lines: Vec<_> = failed.iter().map(line).collect();
   lines.join("\n")
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::health::Kind;

   #[test]
   fn every_broken_patch_gets_its_own_line() {
      let patch = |name, error: Option<&str>| {
         Patch {
            name,
            kind: Kind::Critical,
            error: error.map(str::to_owned),
         }
      };
      let failed = [patch("modal", Some("it moved")), patch("gateway", None)];
      assert_eq!(listed(&failed), "- modal: it moved\n- gateway: failed");
   }
}
