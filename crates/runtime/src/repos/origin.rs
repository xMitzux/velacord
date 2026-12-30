use std::{
   collections::BTreeMap,
   path::PathBuf,
   sync::Mutex,
};

use super::disk;
use crate::shared::held;

const FILE: &str = "plugin-sources.json";

pub type Sources = BTreeMap<String, String>;

struct Origins {
   file:    PathBuf,
   sources: Sources,
}

static ORIGINS: Mutex<Option<Origins>> = Mutex::new(None);

impl Origins {
   fn load() -> Option<Self> {
      let file = disk::in_home(FILE)?;
      let sources = disk::read(&file);
      Some(Self { file, sources })
   }

   fn set(&mut self, name: &str, repo: Option<&str>) {
      if self.sources.get(name).map(String::as_str) == repo {
         return;
      }
      match repo {
         Some(repo) => self.sources.insert(name.to_owned(), repo.to_owned()),
         None => self.sources.remove(name),
      };
      if let Err(error) = disk::write(&self.file, &self.sources) {
         log::error!("noting where {name} is from failed: {error}");
      }
   }
}

fn with<T>(run: impl FnOnce(&mut Origins) -> T) -> Option<T> {
   let mut origins = held(&ORIGINS);
   if origins.is_none() {
      *origins = Origins::load();
   }
   origins.as_mut().map(run)
}

#[must_use]
pub fn sources() -> Sources {
   with(|origins| origins.sources.clone()).unwrap_or_default()
}

pub(crate) fn record(name: &str, repo: Option<&str>) {
   with(|origins| origins.set(name, repo));
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn where_a_plugin_came_from_is_kept_on_disk() {
      let folder = disk::tests::folder("origins");
      let file = folder.join(FILE);
      let mut origins = Origins {
         file:    file.clone(),
         sources: disk::read(&file),
      };
      origins.set("one", None);
      assert!(!file.exists());
      origins.set("one", Some("https://a.b/"));
      origins.set("two", Some("https://c.d/"));
      assert_eq!(disk::read::<Sources>(&file), origins.sources);
      origins.set("one", None);
      assert_eq!(Vec::from_iter(disk::read::<Sources>(&file).into_keys()), [
         "two"
      ]);
      std::fs::remove_dir_all(folder).unwrap();
   }
}
