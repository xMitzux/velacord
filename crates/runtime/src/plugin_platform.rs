use std::env::consts::{
   ARCH,
   OS,
};

type Groups = &'static [(&'static str, &'static [&'static str])];

const FAMILIES: Groups = &[
   ("desktop", &["windows", "linux", "macos"]),
   ("mobile", &["android", "ios"]),
];

const CPUS: Groups = &[
   ("x86", &["x86", "x86_64"]),
   ("i686", &["x86"]),
   ("x86_64", &["x86_64"]),
   ("arm", &["arm", "aarch64"]),
   ("armv7", &["arm"]),
   ("arm64", &["aarch64"]),
   ("aarch64", &["aarch64"]),
];

fn holds(groups: Groups, name: &str, member: &str) -> Option<bool> {
   let (_, members) = groups.iter().find(|(group, _)| *group == name)?;
   Some(members.contains(&member))
}

fn runs_on(target: &str, os: &str, arch: &str) -> bool {
   match target.split_once('-') {
      Some((system, cpu)) => system == os && holds(CPUS, cpu, arch).unwrap_or(false),
      None => holds(FAMILIES, target, os).unwrap_or(target == os),
   }
}

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
#[serde(untagged)]
pub enum PluginPlatform {
   #[default]
   #[serde(skip)]
   All,
   One(String),
   AnyOf(Vec<String>),
}

impl PluginPlatform {
   fn matches(&self, os: &str, arch: &str) -> bool {
      let targets = match self {
         Self::All => return true,
         Self::One(target) => std::slice::from_ref(target),
         Self::AnyOf(targets) => targets,
      };
      targets.iter().any(|target| runs_on(target, os, arch))
   }

   #[must_use]
   pub fn supported(&self) -> bool {
      let host = crate::platform().map(|platform| platform.host());
      let (os, arch) = host.unwrap_or((OS, ARCH));
      self.matches(os, arch)
   }

   pub(crate) const fn unrestricted(&self) -> bool {
      matches!(self, Self::All)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_target_is_a_family_a_system_or_a_system_with_its_cpu() {
      let systems = [
         ("windows", "x86_64"),
         ("linux", "aarch64"),
         ("macos", "aarch64"),
         ("android", "arm"),
      ];
      for (target, runs) in [
         ("desktop", [true, true, true, false]),
         ("mobile", [false, false, false, true]),
         ("windows", [true, false, false, false]),
         ("windows-x86", [true, false, false, false]),
         ("windows-i686", [false; 4]),
         ("linux-arm", [false, true, false, false]),
         ("macos-arm64", [false, false, true, false]),
         ("android-aarch64", [false; 4]),
         ("android-armv7", [false, false, false, true]),
         ("linux-riscv64", [false; 4]),
         ("desktop-x86_64", [false; 4]),
         ("Windows", [false; 4]),
         ("", [false; 4]),
      ] {
         let found = systems.map(|(os, arch)| PluginPlatform::One(target.into()).matches(os, arch));
         assert_eq!(found, runs, "{target}");
      }
   }

   #[test]
   fn a_plugin_without_targets_runs_everywhere() {
      let of = |targets: &[&str]| {
         let targets = targets.iter().map(|target| (*target).to_owned());
         PluginPlatform::AnyOf(targets.collect())
      };
      let named = of(&["android", "linux-x86_64"]);
      assert!(named.matches("android", "aarch64") && named.matches("linux", "x86_64"));
      assert!(!named.matches("linux", "aarch64") && !named.unrestricted());
      let everywhere = PluginPlatform::default();
      assert!(everywhere.supported() && everywhere.unrestricted());
      assert!(!of(&[]).supported());
   }
}
