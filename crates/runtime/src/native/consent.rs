use std::{
   collections::{
      BTreeMap,
      BTreeSet,
   },
   fs,
   sync::Mutex,
   thread,
};

use serde::{
   Deserialize,
   Serialize,
};

use crate::{
   ChoiceSpec,
   atomic_file,
   permissions::{
      Permission,
      Permissions,
   },
   shared::held,
};

#[derive(Default, Deserialize, Serialize)]
#[serde(from = "Saved")]
pub(super) struct Accepted {
   pub(super) libraries: BTreeSet<String>,
   pub(super) running:   BTreeSet<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Saved {
   Running(BTreeSet<String>),
   Both {
      #[serde(default)]
      libraries: BTreeSet<String>,
      #[serde(default)]
      running:   BTreeSet<String>,
   },
}

impl From<Saved> for Accepted {
   fn from(saved: Saved) -> Self {
      match saved {
         Saved::Both { libraries, running } => Self { libraries, running },
         Saved::Running(running) => {
            Self {
               libraries: running.clone(),
               running,
            }
         },
      }
   }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(super) struct Consent {
   pub(super) plugins: BTreeMap<String, Accepted>,
}

const FILE: &str = "native.json";

impl Consent {
   fn parse(saved: &[u8]) -> Self {
      serde_json::from_slice(saved).unwrap_or_else(|error| {
         log::error!("{FILE}: {error}");
         Self::default()
      })
   }

   pub(super) fn read() -> Self {
      let saved = super::in_home(FILE).and_then(|file| fs::read(file).ok());
      saved.map_or_else(Self::default, |saved| Self::parse(&saved))
   }

   fn write(&self) {
      let Some(file) = super::in_home(FILE) else {
         return;
      };
      let json = serde_json::to_vec(self).map_err(Into::into);
      if let Err(error) = json.and_then(|json| atomic_file::replace(&file, &json)) {
         log::error!("{}: {error}", file.display());
      }
   }

   fn covers(&self, plugin: &str) -> bool {
      self.plugins.contains_key(plugin)
   }
}

struct Answers {
   asked:     BTreeSet<Question>,
   declined:  BTreeSet<String>,
   takes_any: BTreeSet<String>,
   started:   BTreeSet<String>,
}

static ANSWERS: Mutex<Answers> = Mutex::new(Answers {
   asked:     BTreeSet::new(),
   declined:  BTreeSet::new(),
   takes_any: BTreeSet::new(),
   started:   BTreeSet::new(),
});

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Question {
   plugin:  String,
   library: Option<String>,
}

impl Question {
   fn about(plugin: &str) -> Self {
      Self {
         plugin:  plugin.to_owned(),
         library: None,
      }
   }

   fn words(&self) -> [String; 2] {
      let Self { plugin, library } = self;
      let (code, wish) = match library {
         Some(_) => {
            (
               "new native code",
               "load native code you haven't allowed before",
            )
         },
         None => ("native code", "run its own native code inside Discord"),
      };
      let title = format!("Let {plugin} run {code}?");
      let message = format!(
         "{plugin} wants to {wish}. Native code can do anything Discord can: read your messages \
          and token, act as you, and run programs on this device. Velacord cannot check or limit \
          it. Allow it only if you trust whoever made {plugin}."
      );
      [title, message]
   }

   fn ask_once(self) {
      if held(&ANSWERS).asked.insert(self.clone()) {
         thread::spawn(move || self.ask());
      }
   }

   fn ask(self) {
      let Some(platform) = crate::platform() else {
         return;
      };
      let [title, message] = self.words();
      let options = [
         ChoiceSpec::new("Allow Native Code", true),
         ChoiceSpec::new("Not Now", false),
      ];
      let picked = platform.choose(Some(&title), Some(&message), &options);
      let Self { plugin, library } = self;
      log::info!("{plugin} asks to run native code {library:?}: {picked:?}");
      if matches!(picked, Ok(Some(0))) {
         accept(&plugin, library);
         crate::reload(&plugin);
      } else if library.is_none() {
         held(&ANSWERS).declined.insert(plugin);
         platform.backdrop_changed();
      }
   }
}

fn accept(plugin: &str, library: Option<String>) {
   let mut answers = held(&ANSWERS);
   answers.declined.remove(plugin);
   let mut consent = Consent::read();
   let accepted = consent.plugins.entry(plugin.to_owned()).or_default();
   match library {
      Some(sha256) => accepted.libraries.insert(sha256),
      None => answers.takes_any.insert(plugin.to_owned()),
   };
   consent.write();
}

#[must_use]
pub fn grant(plugin: &str, mut permissions: Permissions) -> Permissions {
   if permissions.0.contains(&Permission::Native) && !allowed(plugin) {
      permissions.0.remove(&Permission::Native);
   }
   permissions
}

pub(crate) fn allowed(plugin: &str) -> bool {
   let allowed = Consent::read().covers(plugin);
   if !allowed {
      Question::about(plugin).ask_once();
   }
   allowed
}

#[must_use]
pub fn declined(plugin: &str) -> bool {
   held(&ANSWERS).declined.contains(plugin) && !Consent::read().covers(plugin)
}

pub fn ask_again(plugin: &str) {
   let question = Question::about(plugin);
   held(&ANSWERS).asked.remove(&question);
   question.ask_once();
}

pub fn forget(plugin: &str) {
   let mut consent = Consent::read();
   if consent.plugins.remove(plugin).is_some() {
      consent.write();
   }
   held(&ANSWERS).asked.remove(&Question::about(plugin));
   pin(plugin);
}

pub(crate) fn pin(plugin: &str) {
   held(&ANSWERS).takes_any.remove(plugin);
}

pub(super) fn allows_library(plugin: &str, sha256: &str) -> bool {
   let mut consent = Consent::read();
   let Some(accepted) = consent.plugins.get_mut(plugin) else {
      return true;
   };
   if accepted.libraries.contains(sha256) {
      return true;
   }
   if held(&ANSWERS).takes_any.contains(plugin) {
      accepted.libraries.insert(sha256.to_owned());
      consent.write();
      return true;
   }
   let library = Some(sha256.to_owned());
   Question {
      library,
      ..Question::about(plugin)
   }
   .ask_once();
   false
}

pub(super) fn note_running(plugin: &str, sha256: &str) {
   let first = held(&ANSWERS).started.insert(plugin.to_owned());
   change_running(plugin, |running| {
      if first {
         running.retain(|earlier| earlier == sha256);
      }
      running.insert(sha256.to_owned());
   });
}

pub(super) fn note_stopped(plugin: &str) {
   held(&ANSWERS).started.remove(plugin);
   change_running(plugin, BTreeSet::clear);
}

fn change_running(plugin: &str, change: impl FnOnce(&mut BTreeSet<String>)) {
   let mut consent = Consent::read();
   let Some(Accepted { running, .. }) = consent.plugins.get_mut(plugin) else {
      return;
   };
   let before = running.clone();
   change(running);
   if *running != before {
      consent.write();
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn both_ways_consent_was_ever_saved_are_read() {
      let consent = Consent::parse(
         br#"{
            "old": ["aa", "bb"],
            "new": { "libraries": ["cc"], "running": [] },
            "short": { "running": ["dd"] },
            "empty": {}
         }"#,
      );
      let sets = |plugin: &str| {
         let Accepted { libraries, running } = &consent.plugins[plugin];
         [libraries, running].map(|set| set.iter().map(String::as_str).collect::<Vec<_>>())
      };
      assert_eq!(sets("old"), [["aa", "bb"], ["aa", "bb"]]);
      assert_eq!(sets("new"), [vec!["cc"], vec![]]);
      assert_eq!(sets("short"), [vec![], vec!["dd"]]);
      assert_eq!(sets("empty"), [vec![], Vec::<&str>::new()]);
      let written = serde_json::to_value(&consent).unwrap();
      let new = serde_json::json!({ "libraries": ["cc"], "running": [] });
      assert_eq!(written["new"], new);
      assert!(Consent::parse(b"broken").plugins.is_empty());
   }

   #[test]
   fn a_question_names_the_plugin_and_the_danger() {
      let library = Some("aa".to_owned());
      let plugin = Question::about("shader");
      let new = Question {
         library,
         ..plugin.clone()
      };
      assert_eq!(plugin.words()[0], "Let shader run native code?");
      assert_eq!(new.words()[0], "Let shader run new native code?");
      for [_, message] in [plugin.words(), new.words()] {
         assert!(message.starts_with("shader wants to "));
         assert!(message.contains("read your messages and token"));
         assert!(message.ends_with("Allow it only if you trust whoever made shader."));
      }
   }

   #[test]
   fn nothing_changes_for_a_plugin_that_wants_no_native_code() {
      let http = Permissions([Permission::Http].into());
      assert_eq!(grant("consent-test", http).declared(), [Permission::Http]);
   }
}
