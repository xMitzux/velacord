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
   pub kind:  Kind,
   #[serde(skip_serializing_if = "Option::is_none")]
   pub error: Option<String>,
   pub name:  &'static str,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct HookHealth {
   pub patches: Vec<Patch>,
}

static HEALTH: Mutex<HookHealth> = Mutex::new(HookHealth {
   patches: Vec::new(),
});

impl HookHealth {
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
   pub fn worst_failures(&self) -> Vec<Patch> {
      self.failed(Kind::Critical)
   }

   #[must_use]
   pub fn broken_features(&self) -> Vec<Patch> {
      self.failed(Kind::Feature)
   }
}

pub fn require(ok: bool, error: &str) -> Result<(), String> {
   ok.then_some(()).ok_or_else(|| error.to_owned())
}

pub fn record(name: &'static str, kind: Kind, outcome: Result<(), String>) {
   let error = outcome.err();
   if let Some(error) = &error {
      log::warn!("patches: {name} ({kind:?}) is broken: {error}");
   }
   locked(&HEALTH).note(Patch { name, kind, error });
}

pub fn critical(name: &'static str, outcome: Result<(), String>) {
   record(name, Kind::Critical, outcome);
}

pub fn feature(name: &'static str, install: impl FnOnce()) {
   if safe_mode::features_off() && !KEPT_IN_SAFE_MODE.contains(&name) {
      log::info!("safe mode: {name} isn't loaded");
      return;
   }
   let before = console::problems();
   install();
   let outcome = match console::problems().wrapping_sub(before) {
      0 => Ok(()),
      count => {
         Err(format!(
            "{count} warning(s) on the way in, the log has them"
         ))
      },
   };
   record(name, Kind::Feature, outcome);
}

#[must_use]
pub fn snapshot() -> HookHealth {
   locked(&HEALTH).clone()
}

pub fn names(patches: &[Patch]) -> String {
   let names: Vec<_> = patches.iter().map(|patch| patch.name).collect();
   names.join(", ")
}

pub fn report_health() {
   let health = snapshot();
   let (critical, features) = (health.worst_failures(), health.broken_features());
   if critical.is_empty() && features.is_empty() {
      log::info!("patches: all {} work", health.patches.len());
      return;
   }
   log::warn!(
      "patches: critical ones broken [{}], features broken [{}]",
      names(&critical),
      names(&features)
   );
}

fn name_for_people(name: &str) -> String {
   let known = match name {
      "avatar_viewer" => "saving avatars",
      "builtin_commands" => "built-in slash commands",
      "client_commands" => "some plugin actions",
      "completions" => "command suggestions",
      "composer_buttons" => "buttons next to the message box",
      "context_menu" => "right-click menu rows",
      "favorite_media" => "favorite buttons on pictures",
      "gif_picker" => "additions to the GIF picker",
      "message" => "more actions on messages",
      "own_buttons" => "buttons on your own activity",
      "server_list" => "buttons in the server list",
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
   let last = name_for_people(last);
   if others.is_empty() {
      return last;
   }
   let others: Vec<_> = others.iter().map(|name| name_for_people(name)).collect();
   format!("{} and {last}", others.join(", "))
}

#[cfg(test)]
mod tests {
   use super::*;

   fn health(patches: &[(&'static str, Kind, Option<&str>)]) -> HookHealth {
      let mut health = HookHealth::default();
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
      assert_eq!(names(&health.worst_failures()), "gateway");
      assert_eq!(names(&health.broken_features()), "badges, stream");
   }

   #[test]
   fn the_last_word_about_a_patch_counts() {
      let health = health(&[
         ("modal", Kind::Critical, None),
         ("modal", Kind::Critical, Some("it did not render")),
      ]);
      assert_eq!(health.patches.len(), 1);
      assert_eq!(names(&health.worst_failures()), "modal");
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
         r#"[{"kind":"critical","name":"modal"},{"kind":"feature","error":"moved","name":"emoji"}]"#
      );
   }

   #[test]
   fn a_list_of_features_reads_like_a_sentence() {
      assert_eq!(friendly_list(&[]), "");
      assert_eq!(friendly_list(&["completions"]), "command suggestions");
      assert_eq!(
         friendly_list(&["image_zoom", "message", "gif_picker"]),
         "image zoom, more actions on messages and additions to the GIF picker"
      );
   }

   #[test]
   fn what_is_required_and_missing_names_the_reason() {
      assert_eq!(require(true, "gone"), Ok(()));
      assert_eq!(require(false, "gone"), Err("gone".to_owned()));
   }
}
