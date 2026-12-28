use std::env::consts::ARCH;

use crate::{
   config,
   discord_version,
   health::{
      self,
      PatchHealth,
   },
   os,
};

pub fn facts() -> Vec<(&'static str, String)> {
   let discord = discord_version::installed();
   let mut facts = vec![
      ("System", format!("{} ({ARCH})", os::system())),
      ("Discord", discord.unwrap_or_else(|| "unknown".to_owned())),
      ("Patches", patches(&health::snapshot())),
   ];
   if config::load().developer_mode {
      facts.push(("Velacord developer mode", "on".to_owned()));
   }
   facts
}

fn patches(health: &PatchHealth) -> String {
   let all = health.patches.len();
   let mut failed = health.critical_failures();
   failed.extend(health.feature_failures());
   if failed.is_empty() {
      return format!("all {all} ok");
   }
   format!(
      "{} of {all} failed: {}",
      failed.len(),
      health::names(&failed)
   )
}
