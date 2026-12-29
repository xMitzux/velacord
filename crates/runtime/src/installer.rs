use std::fmt;

use crate::{
   BadLink,
   Error,
   NotAPlugin,
   PluginInfo,
   is_wasm,
};

const COMMON_FILES: [&str; 4] = ["bundle", "index", "main", "plugin"];
const COMMON_FOLDERS: [&str; 5] = ["build", "dist", "lib", "out", "src"];
const RAW_GITHUB: &str = "raw.githubusercontent.com";

fn is_one_of(name: &str, known: &[&str]) -> bool {
   known.iter().any(|known| known.eq_ignore_ascii_case(name))
}

fn bad_link(url: &str, problem: BadLink) -> Error {
   let url = url.to_owned();
   Error::Link { url, problem }
}

fn unusable(url: &str) -> Error {
   bad_link(url, BadLink::Unusable)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Link {
   pub name: String,
   pub url:  String,
}

pub fn parse(link: &str) -> Result<Link, Error> {
   let address = link
      .strip_prefix("https://")
      .ok_or_else(|| unusable(link))?;
   let address = address.split('#').next().unwrap_or(address);
   let place = address.split('?').next().unwrap_or(address);
   let mut steps = place.split('/');
   let host = steps.next().unwrap_or_default().to_ascii_lowercase();
   let steps = steps.filter(|step| !step.is_empty()).collect::<Vec<_>>();

   let (path, repo) = match (host.as_str(), &steps[..]) {
      ("github.com", [owner, repo, "blob" | "raw", version, path @ ..]) if !path.is_empty() => {
         let file = path.join("/");
         return Ok(Link {
            name: name_of(link, path, Some(repo))?,
            url:  format!("https://{RAW_GITHUB}/{owner}/{repo}/{version}/{file}"),
         });
      },
      ("github.com", _) => return Err(bad_link(link, BadLink::GitHubPage)),
      (RAW_GITHUB, [_, repo, "refs", "heads" | "tags", _, path @ ..] | [_, repo, _, path @ ..]) => {
         (path, Some(*repo))
      },
      (_, steps) => (steps, None),
   };
   Ok(Link {
      name: name_of(link, path, repo)?,
      url:  format!("https://{address}"),
   })
}

pub fn name_of(link: &str, path: &[&str], repo: Option<&str>) -> Result<String, Error> {
   let (&file, folders) = path.split_last().ok_or_else(|| unusable(link))?;
   let (stem, ending) = file.rsplit_once('.').ok_or_else(|| unusable(link))?;
   if !ending.eq_ignore_ascii_case("wasm") {
      return Err(unusable(link));
   }
   let telling = || {
      let mut nearest_first = folders.iter().rev().copied();
      let folder = nearest_first.find(|folder| !is_one_of(folder, &COMMON_FOLDERS));
      tidy(folder.or(repo)?)
   };
   let name = is_one_of(stem, &COMMON_FILES).then(telling).flatten();
   name.or_else(|| tidy(stem)).ok_or_else(|| unusable(link))
}

fn tidy(name: &str) -> Option<String> {
   let fits = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
   let name = name.replace(|ch| !fits(ch), "-");
   let name = name.trim_matches('-');
   (!name.is_empty()).then(|| name.to_owned())
}

pub fn check(name: &str, code: &[u8]) -> Result<(), Error> {
   if is_wasm(code) {
      return Ok(());
   }
   let start = code.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(code);
   let problem = if start.trim_ascii_start().starts_with(b"<") {
      NotAPlugin::WebPage
   } else {
      NotAPlugin::OtherFile
   };
   let name = name.to_owned();
   Err(Error::NotAPlugin { name, problem })
}

#[derive(Debug, PartialEq, Eq)]
pub enum Exchanged {
   Bundled,
   Installed {
      from: Option<String>,
      to:   Option<String>,
   },
   Nothing,
}

impl Exchanged {
   #[must_use]
   pub fn of(before: Option<&PluginInfo>, to: Option<String>) -> Self {
      let Some(before) = before else {
         return Self::Nothing;
      };
      if !before.installed {
         return Self::Bundled;
      }
      let from = before.header.version.clone();
      Self::Installed { from, to }
   }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Installed {
   pub name:     String,
   pub replaced: Exchanged,
}

impl fmt::Display for Installed {
   fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
      let name = &self.name;
      let versions = match &self.replaced {
         Exchanged::Nothing => return write!(f, "Installed {name}"),
         Exchanged::Bundled => return write!(f, "Installed {name} over the bundled one"),
         Exchanged::Installed { from, to } => from.as_ref().zip(to.as_ref()),
      };
      match versions {
         Some((from, to)) if from == to => write!(f, "Reinstalled {name} {to}"),
         Some((from, to)) => write!(f, "Updated {name} {from} → {to}"),
         None => write!(f, "Updated {name}"),
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn told(link: &str) -> String {
      match parse(link) {
         Ok(Link { name, url }) => format!("{name} {url}"),
         Err(error) => error.to_string(),
      }
   }

   #[test]
   fn links_lead_to_files() {
      let raw = "https://raw.githubusercontent.com";
      for (link, expected) in [
         (
            "https://GitHub.com/o/plugins/blob/main/dist/pin-dms.wasm?plain=1#L3",
            format!("pin-dms {raw}/o/plugins/main/dist/pin-dms.wasm"),
         ),
         (
            "https://github.com/o/r/raw/v1//foo.WASM",
            format!("foo {raw}/o/r/v1/foo.WASM"),
         ),
         (
            &format!("{raw}/o/r/main/plugins/fix-embeds/dist/index.wasm"),
            format!("fix-embeds {raw}/o/r/main/plugins/fix-embeds/dist/index.wasm"),
         ),
         (
            &format!("{raw}/o/cool-plugin/refs/heads/main/index.wasm"),
            format!("cool-plugin {raw}/o/cool-plugin/refs/heads/main/index.wasm"),
         ),
         (
            "https://a.b/index.wasm",
            "index https://a.b/index.wasm".to_owned(),
         ),
         (
            "https://a.b/p/My Plugin.min.wasm?v=2#top",
            "My-Plugin-min https://a.b/p/My Plugin.min.wasm?v=2".to_owned(),
         ),
      ] {
         assert_eq!(told(link), expected);
      }
   }

   #[test]
   fn other_links_are_refused() {
      for link in [
         "http://a.b/a.wasm",
         "https://a.b",
         "https://a.b/a",
         "https://a.b/a.js",
         "https://a.b/---.wasm",
         "https://raw.githubusercontent.com/o/r/main",
         "https://raw.githubusercontent.com/o/r/refs/heads/main",
      ] {
         assert_eq!(told(link), format!("{link}: {}", BadLink::Unusable));
      }
      for page in [
         "https://github.com/o/r",
         "https://github.com/o/r/tree/main/plugins/foo",
      ] {
         assert_eq!(told(page), format!("{page}: {}", BadLink::GitHubPage));
      }
   }

   #[test]
   fn only_components_are_plugins() {
      assert!(check("p", b"\0asm\x0d\0\x01\0").is_ok());
      for (code, expected) in [
         (&b"\xEF\xBB\xBF <!DOCTYPE html>"[..], NotAPlugin::WebPage),
         (b"phoenix.log('hi');", NotAPlugin::OtherFile),
         (b"", NotAPlugin::OtherFile),
      ] {
         let Err(Error::NotAPlugin { name, problem }) = check("p", code) else {
            panic!("{code:?} was taken");
         };
         assert_eq!((&*name, problem), ("p", expected));
      }
   }

   #[test]
   fn an_installation_says_what_it_did() {
      let version = |version: &str| Some(version.to_owned());
      let updated = |from, to| Exchanged::Installed { from, to };
      for (replaced, expected) in [
         (Exchanged::Nothing, "Installed p"),
         (Exchanged::Bundled, "Installed p over the bundled one"),
         (updated(version("1"), version("2")), "Updated p 1 → 2"),
         (updated(version("2"), version("2")), "Reinstalled p 2"),
         (updated(None, version("2")), "Updated p"),
      ] {
         let name = "p".to_owned();
         assert_eq!(Installed { name, replaced }.to_string(), expected);
      }
   }
}
