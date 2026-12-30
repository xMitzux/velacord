use std::{
   env,
   process::Command,
};

#[path = "../platform.rs"] mod platform;

fn main() {
   platform::aliases();
   println!("cargo:rerun-if-changed=../../.git/logs/HEAD");
   let version = given("VELACORD_VERSION").or_else(last_commit);
   let mut version = version.unwrap_or_else(|| "0".to_owned());
   if let Some(run) = given("VELACORD_PRERELEASE") {
      let is_number = run.len() <= 10 && run.bytes().all(|byte| byte.is_ascii_digit());
      assert!(
         is_number,
         "VELACORD_PRERELEASE holds {run:?}, that isn't the number of a run"
      );
      version = format!("{version}-pre.{run}");
   }
   println!("cargo:rustc-env=PHOENIX_VERSION={version}");
}

fn given(variable: &str) -> Option<String> {
   println!("cargo:rerun-if-env-changed={variable}");
   env::var(variable).ok().filter(|value| !value.is_empty())
}

fn last_commit() -> Option<String> {
   const FORM: [&str; 3] = [
      "--no-show-signature",
      "--format=%cd-%h",
      "--date=format-local:%Y.%m.%d.%H%M",
   ];

   let mut git = Command::new("git");
   git.args(["log", "-1"]).args(FORM).env("TZ", "UTC0");
   let output = git.output().ok()?;
   let version = String::from_utf8(output.stdout).ok()?;
   let version = version.trim();
   (output.status.success() && !version.is_empty()).then(|| version.to_owned())
}
