use std::process::Command;

#[path = "../platform.rs"] mod platform;

fn main() {
   platform::aliases();
   println!("cargo:rerun-if-changed=../../.git/logs/HEAD");
   println!("cargo:rerun-if-env-changed=VELACORD_VERSION");
   println!("cargo:rerun-if-env-changed=VELACORD_PRERELEASE");
   let git = || {
      Command::new("git")
         .args([
            "log",
            "-1",
            "--no-show-signature",
            "--format=%cd-%h",
            "--date=format-local:%Y.%m.%d.%H%M",
         ])
         .env("TZ", "UTC0")
         .output()
         .ok()
         .filter(|output| output.status.success())
         .and_then(|output| String::from_utf8(output.stdout).ok())
         .map(|version| version.trim().to_owned())
         .filter(|version| !version.is_empty())
   };
   let version = std::env::var("VELACORD_VERSION")
      .ok()
      .filter(|version| !version.is_empty())
      .or_else(git)
      .unwrap_or_else(|| "0".to_owned());
   let version = match std::env::var("VELACORD_PRERELEASE") {
      Ok(run) if !run.is_empty() => {
         assert!(
            run.len() <= 10 && run.bytes().all(|byte| byte.is_ascii_digit()),
            "VELACORD_PRERELEASE must be a run number, not {run:?}"
         );
         format!("{version}-pre.{run}")
      },
      _ => version,
   };
   println!("cargo:rustc-env=PHOENIX_VERSION={version}");
}
