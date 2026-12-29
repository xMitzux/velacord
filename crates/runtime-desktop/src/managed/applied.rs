use std::{
   fs,
   io::ErrorKind,
   path::Path,
   sync::OnceLock,
};

use phoenix_runtime::update::{
   Channel,
   VERSION,
};

use super::{
   STAMP,
   managed,
};
use crate::config;

const MARKER: &str = "in-app-update";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
   NotLoaded {
      running: String,
   },
   Exchanged {
      auto_update: bool,
      by:          String,
   },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
   Took,
   Kept { why: Kept, version: String },
   Nothing,
}

impl Kept {
   pub fn describe(&self) -> String {
      let (by, auto_update) = match self {
         Self::Exchanged { by, auto_update } => (by, *auto_update),
         Self::NotLoaded { running } => {
            return format!(
               "it is installed, but Discord started with {running}. Quit Discord from the tray \
                and open Velacord again"
            );
         },
      };
      let replaced = format!("Velacord's launcher replaced it with {by} when Discord restarted");
      if auto_update {
         let channel = Channel::of_version(by).label();
         format!(
            "{replaced}, the loader the site lists for the {channel} channel and this Discord \
             build (auto update is on in launcher.conf)"
         )
      } else {
         format!(
            "{replaced}. Auto update is off in launcher.conf, so the launcher only does that when \
             the channel there differs from the installed loader's"
         )
      }
   }
}

fn outcome(marker: &str, stamp: &str, running: &str, auto_update: bool) -> Applied {
   let (wanted, installed) = (marker.trim(), stamp.trim());
   if wanted.is_empty() {
      return Applied::Nothing;
   }
   let same_channel = Channel::of_version(running) == Channel::of_version(wanted);
   if running == wanted || (running > wanted && same_channel) {
      return Applied::Took;
   }
   let why = if installed.is_empty() || installed == wanted {
      Kept::NotLoaded {
         running: running.to_owned(),
      }
   } else {
      Kept::Exchanged {
         by: installed.to_owned(),
         auto_update,
      }
   };
   Applied::Kept {
      version: wanted.to_owned(),
      why,
   }
}

pub fn applied() -> &'static Applied {
   static APPLIED: OnceLock<Applied> = OnceLock::new();

   APPLIED.get_or_init(|| {
      let Some(loader) = managed() else {
         return Applied::Nothing;
      };
      let marker = loader.with_file_name(MARKER);
      let applied = outcome(
         &text_of(&marker),
         &text_of(&loader.with_file_name(STAMP)),
         VERSION,
         config::load().auto_update,
      );
      match &applied {
         Applied::Nothing => {},
         Applied::Took => {
            if let Err(err) = fs::remove_file(&marker) {
               log::warn!("remove {}: {err}", marker.display());
            }
         },
         Applied::Kept { version, why } => {
            log::warn!("loader update {version} did not apply: {}", why.describe());
         },
      }
      applied
   })
}

fn text_of(file: &Path) -> String {
   fs::read_to_string(file).unwrap_or_else(|err| {
      if err.kind() != ErrorKind::NotFound {
         log::warn!("read {}: {err}", file.display());
      }
      String::new()
   })
}

pub fn kept(version: &str) -> Option<&'static Kept> {
   match applied() {
      Applied::Kept { version: kept, why } if kept == version => Some(why),
      _ => None,
   }
}

pub fn record_installed(loader: &Path, version: &str) {
   applied();
   let marker = loader.with_file_name(MARKER);
   if let Err(err) = fs::write(&marker, format!("{version}\n")) {
      log::warn!("write {}: {err}", marker.display());
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const OLD: &str = "2026.12.01.0900-0123456";
   const NEW: &str = "2026.12.08.0900-def5678";
   const NEWER: &str = "2026.12.09.0900-fedcba9";
   const EARLY: &str = "2026.12.09.0900-def5678-pre.42";

   fn kept(why: Kept) -> Applied {
      Applied::Kept {
         version: NEW.to_owned(),
         why,
      }
   }

   #[test]
   fn an_update_took_if_it_or_a_newer_one_runs() {
      assert_eq!(outcome("", OLD, OLD, true), Applied::Nothing);
      assert_eq!(outcome("\n", OLD, OLD, true), Applied::Nothing);
      assert_eq!(outcome(&format!("{NEW}\n"), NEW, NEW, true), Applied::Took);
      assert_eq!(outcome(NEW, NEWER, NEWER, true), Applied::Took);
   }

   #[test]
   fn an_update_the_launcher_took_back_names_what_came_instead() {
      for auto_update in [true, false] {
         for by in [OLD, EARLY] {
            let why = Kept::Exchanged {
               by: by.to_owned(),
               auto_update,
            };
            assert_eq!(outcome(NEW, by, by, auto_update), kept(why.clone()));
            let said = why.describe();
            assert!(
               said.contains(&format!("replaced it with {by} when")),
               "{said}"
            );
            assert_eq!(said.contains("auto update is on"), auto_update, "{said}");
            assert_eq!(said.contains("Auto update is off"), !auto_update, "{said}");
         }
      }
      let early = Kept::Exchanged {
         by:          EARLY.to_owned(),
         auto_update: true,
      };
      assert!(early.describe().contains("the Prerelease channel"));
   }

   #[test]
   fn an_installed_update_that_does_not_run_says_so() {
      let why = Kept::NotLoaded {
         running: OLD.to_owned(),
      };
      assert!(why.describe().contains(&format!("started with {OLD}.")));
      assert_eq!(outcome(NEW, NEW, OLD, true), kept(why.clone()));
      assert_eq!(outcome(NEW, "", OLD, true), kept(why));
   }
}
