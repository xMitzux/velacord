mod disk;
mod index;
mod origin;

use std::{
   collections::BTreeMap,
   path::PathBuf,
   sync::Mutex,
   thread,
};

pub use index::{
   label,
   link_to_index,
   parse_index,
};
pub(crate) use origin::record;
pub use origin::{
   Sources,
   sources,
};
use sha2::Digest as _;

pub use crate::update::Catalog as Fetch;
use crate::{
   Error,
   installer::Installed,
   shared::held,
   update::CatalogPlugin,
};

const FILE: &str = "repos.json";

#[derive(Clone)]
pub struct PluginRepo {
   pub url:   String,
   pub state: Fetch,
}

impl PluginRepo {
   #[must_use]
   pub fn label(&self) -> String {
      label(&self.url)
   }
}

struct Added {
   file:  PathBuf,
   repos: Vec<PluginRepo>,
}

static ADDED: Mutex<Option<Added>> = Mutex::new(None);

impl Added {
   fn load(file: PathBuf) -> Self {
      let mut urls: Vec<String> = disk::read(&file);
      urls.retain(|url| url.starts_with("https://"));
      urls.dedup();
      let repos = urls.into_iter().map(|url| {
         PluginRepo {
            url,
            state: Fetch::Unasked,
         }
      });
      Self {
         repos: repos.collect(),
         file,
      }
   }

   fn urls(&self) -> impl Iterator<Item = &str> {
      self.repos.iter().map(|repo| repo.url.as_str())
   }

   fn save(&self, urls: &[&str]) -> Result<(), Error> {
      disk::write(&self.file, &urls)
   }

   fn refuse_twice(&self, url: &str) -> Result<(), Error> {
      match self.urls().any(|added| added == url) {
         true => Err(format!("You already have {}", label(url)).into()),
         false => Ok(()),
      }
   }

   fn add(&mut self, url: &str, plugins: Vec<CatalogPlugin>) -> Result<(), Error> {
      self.refuse_twice(url)?;
      self.save(&self.urls().chain([url]).collect::<Vec<_>>())?;
      self.repos.push(PluginRepo {
         url:   url.to_owned(),
         state: Fetch::Loaded(plugins),
      });
      Ok(())
   }

   fn remove(&mut self, url: &str) -> Result<(), Error> {
      self.save(
         &self
            .urls()
            .filter(|&added| added != url)
            .collect::<Vec<_>>(),
      )?;
      self.repos.retain(|repo| repo.url != url);
      Ok(())
   }

   fn start_fetching(&mut self, again: bool) -> Vec<String> {
      let due = self.repos.iter_mut().filter(|repo| {
         match repo.state {
            Fetch::Unasked => true,
            Fetch::Loading => false,
            Fetch::Loaded(_) | Fetch::Failed(_) => again,
         }
      });
      let started = due.map(|repo| {
         repo.state = Fetch::Loading;
         repo.url.clone()
      });
      started.collect()
   }

   fn finish_fetching(&mut self, url: &str, state: Fetch) {
      if let Some(repo) = self.repos.iter_mut().find(|repo| repo.url == url) {
         repo.state = state;
      }
   }
}

fn with<T>(run: impl FnOnce(&mut Added) -> T) -> Result<T, Error> {
   let mut added = held(&ADDED);
   if added.is_none() {
      *added = disk::in_home(FILE).map(Added::load);
   }
   added.as_mut().map(run).ok_or(Error::NotStarted)
}

#[must_use]
pub fn list() -> Vec<PluginRepo> {
   with(|added| added.repos.clone()).unwrap_or_default()
}

pub fn add(input: &str) -> Result<String, Error> {
   let url = link_to_index(input)?;
   with(|added| added.refuse_twice(&url))??;
   let plugins = index::fetch(&url)?;
   if plugins.is_empty() {
      return Err(format!("{} has no plugins for Velacord", label(&url)).into());
   }
   with(|added| added.add(&url, plugins))??;
   log::info!("plugin list added: {url}");
   crate::redraw_settings();
   Ok(url)
}

pub fn remove(url: &str) -> Result<(), Error> {
   with(|added| added.remove(url))??;
   log::info!("plugin list removed: {url}");
   crate::redraw_settings();
   Ok(())
}

pub fn load_each(again: bool) {
   let due = with(|added| added.start_fetching(again)).unwrap_or_default();
   if due.is_empty() {
      return;
   }
   crate::redraw_settings();
   for url in due {
      thread::spawn(move || {
         let state = index::fetch(&url).map_or_else(
            |error| {
               log::info!("trouble with plugin list {url}: {error}");
               Fetch::Failed(error)
            },
            Fetch::Loaded,
         );
         if with(|added| added.finish_fetching(&url, state)).is_ok() {
            crate::redraw_settings();
         }
      });
   }
}

#[must_use]
pub fn find(repo: &str, name: &str) -> Option<CatalogPlugin> {
   let found = with(|added| {
      let repo = added.repos.iter().find(|added| added.url == repo)?;
      let Fetch::Loaded(plugins) = &repo.state else {
         return None;
      };
      plugins.iter().find(|plugin| plugin.name == name).cloned()
   });
   found.ok()?
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
   pub url:    String,
   pub sha256: Option<String>,
}

#[must_use]
pub fn sha256(bytes: &[u8]) -> String {
   crate::hex(&sha2::Sha256::digest(bytes))
}

pub fn fetch_checked(
   Download {
      url,
      sha256: listed,
   }: &Download,
) -> Result<Vec<u8>, Error> {
   let bytes = crate::fetch::get(url)?;
   if let Some(expected) = listed {
      let actual = sha256(&bytes);
      if actual != *expected {
         let problem = format!("{url} has the SHA-256 {actual}, its list says {expected}");
         return Err(problem.into());
      }
   }
   Ok(bytes)
}

pub fn install(repo: &str, name: &str, download: &Download) -> Result<Installed, Error> {
   let code = fetch_checked(download)?;
   crate::add(name.to_owned(), code, &download.url, Some(repo))
}

pub(crate) struct Newer {
   pub name:     String,
   pub download: Download,
   pub crc:      u32,
}

fn newer(name: &str, mut download: Download) -> Result<Option<Newer>, Error> {
   if download.sha256.is_some() && download.sha256 == crate::sha256_of_code(name) {
      return Ok(None);
   }
   let code = fetch_checked(&download)?;
   let crc = crc32fast::hash(&code);
   if crate::installed_crc(name).is_none_or(|installed| installed == crc) {
      return Ok(None);
   }
   download.sha256.get_or_insert_with(|| sha256(&code));
   let name = name.to_owned();
   Ok(Some(Newer {
      name,
      download,
      crc,
   }))
}

pub(crate) fn updates(installed: &[(String, String)]) -> Vec<Newer> {
   let added = with(|added| Vec::from_iter(added.urls().map(str::to_owned))).unwrap_or_default();
   let mut wanted = BTreeMap::<&str, Vec<&str>>::new();
   for (name, repo) in installed.iter().filter(|(_, repo)| added.contains(repo)) {
      wanted.entry(repo).or_default().push(name);
   }
   let mut found = Vec::new();
   for (repo, names) in wanted {
      let mut plugins = index::fetch(repo).unwrap_or_else(|error| {
         log::info!("updates: the plugin list {repo} can't be read: {error}");
         Vec::new()
      });
      for name in names {
         let listed = plugins.iter_mut().find(|plugin| plugin.name == name);
         let download = listed.and_then(|plugin| plugin.download.take());
         match download.map(|download| newer(name, download)) {
            Some(Ok(update)) => found.extend(update),
            Some(Err(error)) => log::info!("updates: {name} from {repo} can't be read: {error}"),
            None => {},
         }
      }
   }
   found
}

#[cfg(test)]
mod tests {
   use super::*;

   const FIRST: &str = "https://a.example.org/index.json";
   const SECOND: &str = "https://github.com/some/one/releases/latest/download/external.json";

   #[test]
   fn added_lists_are_kept_on_disk() {
      let folder = disk::tests::folder("added");
      let file = folder.join(FILE);
      let mut added = Added::load(file.clone());
      assert!(added.repos.is_empty());
      added.add(FIRST, Vec::new()).unwrap();
      added.add(SECOND, Vec::new()).unwrap();
      let twice = added.add(SECOND, Vec::new()).unwrap_err().to_string();
      assert_eq!(twice, "You already have some/one");
      assert_eq!(Vec::from_iter(Added::load(file.clone()).urls()), [
         FIRST, SECOND
      ]);
      added.remove(FIRST).unwrap();
      added.remove("https://unknown.example.org/").unwrap();
      assert_eq!(disk::read::<Vec<String>>(&file), [SECOND]);
      std::fs::write(&file, format!(r#"["http://x.y/", "{FIRST}", "{FIRST}"]"#)).unwrap();
      assert_eq!(Vec::from_iter(Added::load(file).urls()), [FIRST]);
      std::fs::remove_dir_all(folder).unwrap();
   }

   #[test]
   fn a_list_is_fetched_once_unless_asked_again() {
      let repo = |url: &str| {
         PluginRepo {
            url:   url.to_owned(),
            state: Fetch::Unasked,
         }
      };
      let mut added = Added {
         file:  PathBuf::new(),
         repos: vec![repo(FIRST), repo(SECOND)],
      };
      assert_eq!(added.start_fetching(false), [FIRST, SECOND]);
      assert!(added.start_fetching(true).is_empty());
      added.finish_fetching(FIRST, Fetch::Failed("no answer".to_owned()));
      assert!(added.start_fetching(false).is_empty());
      assert_eq!(added.start_fetching(true), [FIRST]);
   }

   #[test]
   fn a_hash_is_written_in_small_letters() {
      let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
      assert_eq!(sha256(b""), empty);
   }
}
