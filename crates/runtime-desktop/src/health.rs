use std::sync::{
   Mutex,
   PoisonError,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
   Critical,
   Feature,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Patch {
   pub name:  &'static str,
   pub kind:  Kind,
   #[serde(skip_serializing_if = "Option::is_none")]
   pub error: Option<String>,
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct PatchHealth {
   pub patches: Vec<Patch>,
}

impl PatchHealth {
   fn record(&mut self, name: &'static str, kind: Kind, outcome: Result<(), String>) {
      let patch = Patch {
         name,
         kind,
         error: outcome.err(),
      };
      match self.patches.iter_mut().find(|known| known.name == name) {
         Some(known) => *known = patch,
         None => self.patches.push(patch),
      }
   }

   fn failed(&self, kind: Kind) -> impl Iterator<Item = &Patch> {
      self
         .patches
         .iter()
         .filter(move |patch| patch.kind == kind && patch.error.is_some())
   }

   #[must_use]
   pub fn critical_failures(&self) -> Vec<Patch> {
      self.failed(Kind::Critical).cloned().collect()
   }

   #[must_use]
   pub fn feature_failures(&self) -> Vec<Patch> {
      self.failed(Kind::Feature).cloned().collect()
   }
}

static HEALTH: Mutex<PatchHealth> = Mutex::new(PatchHealth {
   patches: Vec::new(),
});

fn health() -> std::sync::MutexGuard<'static, PatchHealth> {
   HEALTH.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn require(ok: bool, error: &str) -> Result<(), String> {
   if ok { Ok(()) } else { Err(error.to_owned()) }
}

pub fn critical(name: &'static str, outcome: Result<(), String>) {
   record(name, Kind::Critical, outcome);
}

pub fn record(name: &'static str, kind: Kind, outcome: Result<(), String>) {
   if let Err(err) = &outcome {
      log::warn!("patch health: {name} ({kind:?}) failed: {err}");
   }
   health().record(name, kind, outcome);
}

const KEPT_IN_SAFE_MODE: [&str; 3] = ["build_expiry", "installed_build", "restart"];

pub fn feature(name: &'static str, install: impl FnOnce()) {
   if crate::safe_mode::features_off() && !KEPT_IN_SAFE_MODE.contains(&name) {
      log::info!("safe mode: {name} stays off");
      return;
   }
   let before = phoenix_runtime::console::problems();
   install();
   let logged = phoenix_runtime::console::problems().wrapping_sub(before);
   let outcome = if logged == 0 {
      Ok(())
   } else {
      Err(format!("{logged} warning(s) while installing, see the log"))
   };
   record(name, Kind::Feature, outcome);
}

#[must_use]
pub fn snapshot() -> PatchHealth {
   health().clone()
}

pub fn log_summary() {
   let health = snapshot();
   let names = |patches: Vec<Patch>| {
      patches
         .iter()
         .map(|patch| patch.name)
         .collect::<Vec<_>>()
         .join(", ")
   };
   let (critical, feature) = (health.critical_failures(), health.feature_failures());
   if critical.is_empty() && feature.is_empty() {
      log::info!("patch health: all {} patches ok", health.patches.len());
   } else {
      log::warn!(
         "patch health: critical failed [{}], features failed [{}]",
         names(critical),
         names(feature)
      );
   }
}

#[cfg(test)]
mod tests {
   use super::{
      Kind,
      PatchHealth,
   };

   #[test]
   fn sorts_failures_by_kind() {
      let mut health = PatchHealth::default();
      health.record("access_gate", Kind::Critical, Ok(()));
      health.record("gateway", Kind::Critical, Err("no registry".to_owned()));
      health.record("badges", Kind::Feature, Err("moved".to_owned()));
      health.record("emoji", Kind::Feature, Ok(()));
      let names = |patches: Vec<super::Patch>| patches.iter().map(|p| p.name).collect::<Vec<_>>();
      assert_eq!(names(health.critical_failures()), ["gateway"]);
      assert_eq!(names(health.feature_failures()), ["badges"]);
   }

   #[test]
   fn a_later_record_replaces_the_earlier_one() {
      let mut health = PatchHealth::default();
      health.record("modal", Kind::Critical, Ok(()));
      health.record(
         "modal",
         Kind::Critical,
         Err("hook installed but did not render".to_owned()),
      );
      assert_eq!(health.patches.len(), 1);
      assert_eq!(health.critical_failures().len(), 1);
   }
}

#[must_use]
pub fn friendly_name(name: &str) -> String {
   match name {
      "completions" => "command suggestions".to_owned(),
      "client_commands" => "some plugin actions".to_owned(),
      "builtin_commands" => "built-in slash commands".to_owned(),
      "message" => "extra message actions".to_owned(),
      "avatar_viewer" => "saving avatars".to_owned(),
      "favorite_media" => "favorite buttons on pictures".to_owned(),
      "user_panel" => "plugin panels above your account".to_owned(),
      "context_menu" => "right-click menu rows".to_owned(),
      "composer_buttons" => "buttons next to the message box".to_owned(),
      "server_list" => "server list buttons".to_owned(),
      "gif_picker" => "GIF picker extras".to_owned(),
      "own_buttons" => "buttons on your own activity".to_owned(),
      other => other.replace('_', " "),
   }
}

#[must_use]
pub fn friendly_list(names: &[&str]) -> String {
   let names: Vec<String> = names.iter().map(|name| friendly_name(name)).collect();
   match names.as_slice() {
      [] => String::new(),
      [one] => one.clone(),
      [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
   }
}
