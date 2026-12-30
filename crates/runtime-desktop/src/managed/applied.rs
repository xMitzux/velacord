use std::{
   fs,
   io,
   path::Path,
   sync::LazyLock,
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
               "it's there, but Discord runs {running}. Quit Discord in the tray and start \
                Velacord once more"
            );
         },
      };
      let replaced = format!("Velacord's launcher replaced it with {by} when Discord restarted");
      if auto_update {
         let channel = Channel::belonging_to_version(by).label();
         format!(
            "{replaced}. The site lists that one for the {channel} channel and this Discord, and \
             launcher.conf lets Velacord update by itself"
         )
      } else {
         format!(
            "{replaced}. launcher.conf doesn't let Velacord update by itself, and the channel \
             there isn't the one of the installed loader"
         )
      }
   }
}

fn outcome(marker: &str, stamp: &str, running: &str, auto_update: bool) -> Applied {
   let (wanted, installed) = (marker.trim(), stamp.trim());
   if wanted.is_empty() {
      return Applied::Nothing;
   }
   let same_channel =
      Channel::belonging_to_version(running) == Channel::belonging_to_version(wanted);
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

static APPLIED: LazyLock<Applied> = LazyLock::new(|| {
   managed().map_or(Applied::Nothing, |loader| {
      settle(loader, config::load().auto_update)
   })
});

pub fn applied() -> &'static Applied {
   &APPLIED
}

fn settle(loader: &Path, auto_update: bool) -> Applied {
   let marker = loader.with_file_name(MARKER);
   let [wanted, installed] = [&marker, &loader.with_file_name(STAMP)].map(|file| text_behind(file));
   let applied = outcome(&wanted, &installed, VERSION, auto_update);
   if applied == Applied::Took {
      warned("remove", &marker, fs::remove_file(&marker));
   }
   if let Applied::Kept { version, why } = &applied {
      log::warn!("Velacord {version} isn't in place: {}", why.describe());
   }
   applied
}

fn warned(step: &str, file: &Path, done: io::Result<()>) {
   if let Err(err) = done {
      log::warn!("{step} {}: {err}", file.display());
   }
}

fn text_behind(file: &Path) -> String {
   let text = fs::read_to_string(file);
   if let Err(err) = &text
      && err.kind() != io::ErrorKind::NotFound
   {
      log::warn!("read {}: {err}", file.display());
   }
   text.unwrap_or_default()
}

pub fn kept(version: &str) -> Option<&'static Kept> {
   let Applied::Kept {
      version: wanted,
      why,
   } = applied()
   else {
      return None;
   };
   (wanted == version).then_some(why)
}

pub fn note_installed(loader: &Path, version: &str) {
   applied();
   let marker = loader.with_file_name(MARKER);
   warned("write", &marker, fs::write(&marker, format!("{version}\n")));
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
            assert_eq!(said.contains("lets Velacord update"), auto_update, "{said}");
            assert_eq!(
               said.contains("doesn't let Velacord"),
               !auto_update,
               "{said}"
            );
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
      assert!(why.describe().contains(&format!("Discord runs {OLD}.")));
      assert_eq!(outcome(NEW, NEW, OLD, true), kept(why.clone()));
      assert_eq!(outcome(NEW, "", OLD, true), kept(why));
   }

   #[test]
   fn a_note_goes_once_its_update_runs_and_stays_until_then() {
      let folder = std::env::temp_dir().join(format!("velacord-applied-{}", std::process::id()));
      fs::create_dir_all(&folder).unwrap();
      let (loader, marker) = (folder.join("loader.bin"), folder.join(MARKER));
      let later = format!("{VERSION}1");
      let not_loaded = Applied::Kept {
         version: later.clone(),
         why:     Kept::NotLoaded {
            running: VERSION.to_owned(),
         },
      };
      assert_eq!(settle(&loader, true), Applied::Nothing);
      for (noted, ends, is_left) in [(VERSION, Applied::Took, false), (&later, not_loaded, true)] {
         fs::write(&marker, format!("{noted}\n")).unwrap();
         assert_eq!((settle(&loader, true), marker.is_file()), (ends, is_left));
      }
      fs::remove_dir_all(folder).unwrap();
   }
}
