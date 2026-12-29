mod disk;
mod index;
mod origin;

use std::{
   collections::BTreeMap,
   io,
   path::PathBuf,
   sync::Mutex,
   thread,
};

pub use index::{
   index_url,
   label,
   parse_index,
};
pub(crate) use origin::record;
pub use origin::{
   Sources,
   sources,
};
use sha2::Digest as _;

use crate::{
   installer::Installed,
   shared::held,
   update::CatalogPlugin,
};

const FILE: &str = "repos.json";

#[derive(Debug, flub::Error)]
pub enum RepoError {
   #[error("{0}: give an https:// link to a plugin index, or a GitHub owner/repo")]
   Address(String),
   #[error("{0} is already added")]
   Duplicate(String),
   #[error("{0} lists no plugins Velacord can install")]
   Empty(String),
   #[error("{0}")]
   Fetch(String),
   #[error("{path}: {source}")]
   Io {
      path:   PathBuf,
      #[source]
      source: io::Error,
   },
   #[error("the runtime has not started")]
   NotStarted,
}

#[derive(Clone)]
pub enum Fetch {
   Unasked,
   Loading,
   Loaded(Vec<CatalogPlugin>),
   Failed(String),
}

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
      let state = Fetch::Unasked;
      let repos = urls.into_iter().map(|url| {
         PluginRepo {
            url,
            state: state.clone(),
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

   fn save(&self, urls: &[&str]) -> Result<(), RepoError> {
      disk::write(&self.file, &urls)
   }

   fn refuse_twice(&self, url: &str) -> Result<(), RepoError> {
      match self.urls().any(|added| added == url) {
         true => Err(RepoError::Duplicate(label(url))),
         false => Ok(()),
      }
   }

   fn add(&mut self, url: &str, plugins: Vec<CatalogPlugin>) -> Result<(), RepoError> {
      self.refuse_twice(url)?;
      self.save(&self.urls().chain([url]).collect::<Vec<_>>())?;
      self.repos.push(PluginRepo {
         url:   url.to_owned(),
         state: Fetch::Loaded(plugins),
      });
      Ok(())
   }

   fn remove(&mut self, url: &str) -> Result<(), RepoError> {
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

fn with<T>(run: impl FnOnce(&mut Added) -> T) -> Option<T> {
   let mut added = held(&ADDED);
   if added.is_none() {
      *added = disk::in_home(FILE).map(Added::load);
   }
   added.as_mut().map(run)
}

#[must_use]
pub fn list() -> Vec<PluginRepo> {
   with(|added| added.repos.clone()).unwrap_or_default()
}

pub fn add(input: &str) -> Result<String, RepoError> {
   let url = index_url(input)?;
   with(|added| added.refuse_twice(&url)).ok_or(RepoError::NotStarted)??;
   let plugins = index::fetch(&url).map_err(RepoError::Fetch)?;
   if plugins.is_empty() {
      return Err(RepoError::Empty(label(&url)));
   }
   with(|added| added.add(&url, plugins)).ok_or(RepoError::NotStarted)??;
   log::info!("added plugin repo {url}");
   crate::refresh_settings();
   Ok(url)
}

pub fn remove(url: &str) -> Result<(), RepoError> {
   with(|added| added.remove(url)).ok_or(RepoError::NotStarted)??;
   log::info!("removed plugin repo {url}");
   crate::refresh_settings();
   Ok(())
}

pub fn fetch_all(again: bool) {
   let due = with(|added| added.start_fetching(again)).unwrap_or_default();
   if due.is_empty() {
      return;
   }
   crate::refresh_settings();
   for url in due {
      thread::spawn(move || {
         let state = index::fetch(&url).map_or_else(
            |error| {
               log::info!("plugin repo {url}: {error}");
               Fetch::Failed(error)
            },
            Fetch::Loaded,
         );
         with(|added| added.finish_fetching(&url, state));
         crate::refresh_settings();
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
   found.flatten()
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

pub fn fetch_checked(download: &Download) -> Result<Vec<u8>, crate::Error> {
   let bytes = crate::fetch::get(&download.url)?;
   let actual = sha256(&bytes);
   match &download.sha256 {
      Some(expected) if *expected != actual => {
         Err(crate::Error::HashMismatch {
            url: download.url.clone(),
            expected: expected.clone(),
            actual,
         })
      },
      _ => Ok(bytes),
   }
}

pub fn install(repo: &str, name: &str, download: &Download) -> Result<Installed, crate::Error> {
   let code = fetch_checked(download)?;
   crate::add(name.to_owned(), code, &download.url, Some(repo))
}

pub(crate) struct Newer {
   pub name:     String,
   pub download: Download,
   pub crc:      u32,
}

fn newer(name: &str, plugins: &[CatalogPlugin]) -> Result<Option<Newer>, crate::Error> {
   let listed = plugins.iter().find(|plugin| plugin.name == name);
   let Some(download) = listed.and_then(|plugin| plugin.download.as_ref()) else {
      return Ok(None);
   };
   if download.sha256.is_some() && download.sha256 == crate::code_sha256(name) {
      return Ok(None);
   }
   let code = fetch_checked(download)?;
   let crc = crc32fast::hash(&code);
   let runs_another = crate::installed_crc(name).is_some_and(|installed| installed != crc);
   Ok(runs_another.then(|| {
      Newer {
         name: name.to_owned(),
         download: Download {
            url:    download.url.clone(),
            sha256: Some(sha256(&code)),
         },
         crc,
      }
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
      let plugins = match index::fetch(repo) {
         Ok(plugins) => plugins,
         Err(error) => {
            log::info!("update check: plugin repo {repo}: {error}");
            continue;
         },
      };
      for name in names {
         match newer(name, &plugins) {
            Ok(update) => found.extend(update),
            Err(error) => log::info!("update check: {name} from {repo}: {error}"),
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
      assert_eq!(twice, "some/one is already added");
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
