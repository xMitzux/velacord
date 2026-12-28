use std::sync::Mutex;

use phoenix_runtime::console;
use serde::Serialize;

use crate::{
   safe_mode,
   switches::locked,
};

const KEPT_IN_SAFE_MODE: [&str; 3] = ["build_expiry", "installed_build", "restart"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
   Critical,
   Feature,
}

#[derive(Clone, Debug, Serialize)]
pub struct Patch {
   pub name:  &'static str,
   pub kind:  Kind,
   #[serde(skip_serializing_if = "Option::is_none")]
   pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct PatchHealth {
   pub patches: Vec<Patch>,
}

static HEALTH: Mutex<PatchHealth> = Mutex::new(PatchHealth {
   patches: Vec::new(),
});

impl PatchHealth {
   fn note(&mut self, patch: Patch) {
      let mut known = self.patches.iter_mut();
      match known.find(|known| known.name == patch.name) {
         Some(known) => *known = patch,
         None => self.patches.push(patch),
      }
   }

   fn failed(&self, kind: Kind) -> Vec<Patch> {
      let failed = |patch: &&Patch| patch.kind == kind && patch.error.is_some();
      self.patches.iter().filter(failed).cloned().collect()
   }

   #[must_use]
   pub fn critical_failures(&self) -> Vec<Patch> {
      self.failed(Kind::Critical)
   }

   #[must_use]
   pub fn feature_failures(&self) -> Vec<Patch> {
      self.failed(Kind::Feature)
   }
}

pub fn require(ok: bool, error: &str) -> Result<(), String> {
   ok.then_some(()).ok_or_else(|| error.to_owned())
}

pub fn record(name: &'static str, kind: Kind, outcome: Result<(), String>) {
   let error = outcome.err();
   if let Some(error) = &error {
      log::warn!("patch health: {name} ({kind:?}) failed: {error}");
   }
   locked(&HEALTH).note(Patch { name, kind, error });
}

pub fn critical(name: &'static str, outcome: Result<(), String>) {
   record(name, Kind::Critical, outcome);
}

pub fn feature(name: &'static str, install: impl FnOnce()) {
   if safe_mode::features_off() && !KEPT_IN_SAFE_MODE.contains(&name) {
      log::info!("safe mode: {name} stays off");
      return;
   }
   let before = console::problems();
   install();
   let outcome = match console::problems().wrapping_sub(before) {
      0 => Ok(()),
      count => Err(format!("{count} warning(s) while installing, see the log")),
   };
   record(name, Kind::Feature, outcome);
}

#[must_use]
pub fn snapshot() -> PatchHealth {
   locked(&HEALTH).clone()
}

pub fn names(patches: &[Patch]) -> String {
   let names: Vec<_> = patches.iter().map(|patch| patch.name).collect();
   names.join(", ")
}

pub fn log_summary() {
   let health = snapshot();
   let (critical, features) = (health.critical_failures(), health.feature_failures());
   if critical.is_empty() && features.is_empty() {
      log::info!("patch health: all {} patches ok", health.patches.len());
      return;
   }
   log::warn!(
      "patch health: critical failed [{}], features failed [{}]",
      names(&critical),
      names(&features)
   );
}

fn friendly_name(name: &str) -> String {
   let known = match name {
      "avatar_viewer" => "saving avatars",
      "builtin_commands" => "built-in slash commands",
      "client_commands" => "some plugin actions",
      "completions" => "command suggestions",
      "composer_buttons" => "buttons next to the message box",
      "context_menu" => "right-click menu rows",
      "favorite_media" => "favorite buttons on pictures",
      "gif_picker" => "GIF picker extras",
      "message" => "extra message actions",
      "own_buttons" => "buttons on your own activity",
      "server_list" => "server list buttons",
      "user_panel" => "plugin panels above your account",
      other => return other.replace('_', " "),
   };
   known.to_owned()
}

#[must_use]
pub fn friendly_list(names: &[&str]) -> String {
   let Some((last, others)) = names.split_last() else {
      return String::new();
   };
   let last = friendly_name(last);
   if others.is_empty() {
      return last;
   }
   let others: Vec<_> = others.iter().map(|name| friendly_name(name)).collect();
   format!("{} and {last}", others.join(", "))
}

#[cfg(test)]
mod tests {
   use super::*;

   fn health(patches: &[(&'static str, Kind, Option<&str>)]) -> PatchHealth {
      let mut health = PatchHealth::default();
      for &(name, kind, error) in patches {
         let error = error.map(str::to_owned);
         health.note(Patch { name, kind, error });
      }
      health
   }

   #[test]
   fn failures_are_sorted_by_how_bad_they_are() {
      let health = health(&[
         ("access_gate", Kind::Critical, None),
         ("gateway", Kind::Critical, Some("no registry")),
         ("badges", Kind::Feature, Some("moved")),
         ("emoji", Kind::Feature, None),
         ("stream", Kind::Feature, Some("gone")),
      ]);
      assert_eq!(names(&health.critical_failures()), "gateway");
      assert_eq!(names(&health.feature_failures()), "badges, stream");
   }

   #[test]
   fn the_last_word_about_a_patch_counts() {
      let health = health(&[
         ("modal", Kind::Critical, None),
         ("modal", Kind::Critical, Some("it did not render")),
      ]);
      assert_eq!(health.patches.len(), 1);
      assert_eq!(names(&health.critical_failures()), "modal");
   }

   #[test]
   fn a_patch_without_an_error_says_nothing_about_one() {
      let health = health(&[
         ("modal", Kind::Critical, None),
         ("emoji", Kind::Feature, Some("moved")),
      ]);
      let json = serde_json::to_string(&health.patches).unwrap();
      assert_eq!(
         json,
         r#"[{"name":"modal","kind":"critical"},{"name":"emoji","kind":"feature","error":"moved"}]"#
      );
   }

   #[test]
   fn a_list_of_features_reads_like_a_sentence() {
      assert_eq!(friendly_list(&[]), "");
      assert_eq!(friendly_list(&["completions"]), "command suggestions");
      assert_eq!(
         friendly_list(&["image_zoom", "message", "gif_picker"]),
         "image zoom, extra message actions and GIF picker extras"
      );
   }

   #[test]
   fn what_is_required_and_missing_names_the_reason() {
      assert_eq!(require(true, "gone"), Ok(()));
      assert_eq!(require(false, "gone"), Err("gone".to_owned()));
   }
}
