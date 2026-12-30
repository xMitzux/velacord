use std::env::consts::ARCH;

use crate::{
   config,
   discord_version,
   health::{
      self,
      HookHealth,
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
      facts.push(("Developer mode for Velacord", "on".to_owned()));
   }
   facts
}

fn patches(health: &HookHealth) -> String {
   let all = health.patches.len();
   let mut failed = health.worst_failures();
   failed.extend(health.broken_features());
   if failed.is_empty() {
      return format!("all {all} work");
   }
   format!(
      "{} of {all} don't work: {}",
      failed.len(),
      health::names(&failed)
   )
}
