mod install;

use std::{
   sync::atomic::{
      AtomicBool,
      Ordering,
   },
   thread,
};

#[cfg(target_os = "linux")]
pub use install::script_value;
pub use install::{
   install_loader,
   installs_loader,
   refresh_launcher,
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

const TITLE: &str = "Velacord - Patch Error";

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
      listed(&health::snapshot().critical_failures())
   );
   if let Loader::Development(path) = managed::loader() {
      let from = path
         .as_ref()
         .map_or_else(String::new, |path| format!(" ({})", path.display()));
      return Err(format!(
         "{broken}\n\nThis is a development build{from}, which Velacord does not update. Build a \
          newer one, or start Discord through the installed Velacord launcher."
      ));
   }
   let question = format!(
      "{broken}\n\nDiscord most likely updated before Velacord did. Check for a Velacord update \
       and install it now?"
   );
   if !confirm(TITLE, &question) {
      log::info!("recovery: update declined");
      return Ok(());
   }

   let update = update::check_blocking().map_err(|err| {
      log::info!("recovery: update check: {err}");
      "Couldn't reach the Velacord update server right now.\n\nCheck your internet connection and \
       try again later from the Velacord tray menu."
         .to_owned()
   })?;
   let update = update.unwrap_or_default();
   let version = update.loader.as_deref().ok_or_else(|| {
      format!(
         "Velacord {VERSION} is already the latest release. Discord likely updated before a \
          Velacord build for it shipped.\n\nUntil one does, start Velacord in access-gate-only \
          mode (--gate-only) to use Discord without plugins, or wait for an update."
      )
   })?;
   install_loader(version, &update).map_err(|err| {
      log::error!("recovery: {err}");
      format!("Installing Velacord {version} failed: {err}")
   })?;
   let left_out = update::stage_plugins(version, &update);
   if !left_out.is_empty() {
      log::warn!("recovery: plugins not staged: {}", left_out.join("; "));
   }
   refresh_launcher();
   log::info!("recovery: installed Velacord {version}, restarting");
   restart().map_err(|err| {
      format!(
         "Velacord updated to {version}, but Discord could not be restarted ({err}). Quit Discord \
          and open Velacord again."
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
