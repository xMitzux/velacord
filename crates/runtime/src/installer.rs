use std::fmt;

use crate::{
   Error,
   PluginFacts,
   Refusal,
   display::display_name,
   is_wasm,
   shared::until,
};

const COMMON_FILES: [&str; 4] = ["bundle", "index", "main", "plugin"];
const COMMON_FOLDERS: [&str; 5] = ["build", "dist", "lib", "out", "src"];
const RAW_GITHUB: &str = "raw.githubusercontent.com";

fn is_one_of(name: &str, known: &[&str]) -> bool {
   known.iter().any(|known| known.eq_ignore_ascii_case(name))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Link {
   pub name: String,
   pub url:  String,
}

pub fn parse(link: &str) -> Result<Link, Error> {
   let unusable = || Refusal::BadLink.of(link);
   let address = link.strip_prefix("https://").ok_or_else(unusable)?;
   let address = until(address, &['#']);
   let mut steps = until(address, &['?']).split('/');
   let host = steps.next().unwrap_or_default().to_ascii_lowercase();
   let steps = steps.filter(|step| !step.is_empty()).collect::<Vec<_>>();

   let (path, repo) = match (host.as_str(), &steps[..]) {
      ("github.com", [owner, repo, "blob" | "raw", version, path @ ..]) if !path.is_empty() => {
         let file = path.join("/");
         return Ok(Link {
            name: label_for(path, Some(repo)).ok_or_else(unusable)?,
            url:  format!("https://{RAW_GITHUB}/{owner}/{repo}/{version}/{file}"),
         });
      },
      ("github.com", _) => return Err(Refusal::GitHubPage.of(link)),
      (RAW_GITHUB, [_, repo, "refs", "heads" | "tags", _, path @ ..] | [_, repo, _, path @ ..]) => {
         (path, Some(*repo))
      },
      (_, steps) => (steps, None),
   };
   Ok(Link {
      name: label_for(path, repo).ok_or_else(unusable)?,
      url:  format!("https://{address}"),
   })
}

#[must_use]
pub fn label_for(path: &[&str], repo: Option<&str>) -> Option<String> {
   let (&file, folders) = path.split_last()?;
   let (stem, ending) = file.rsplit_once('.')?;
   if !ending.eq_ignore_ascii_case("wasm") {
      return None;
   }
   let telling = || {
      let mut nearest_first = folders.iter().rev().copied();
      let folder = nearest_first.find(|folder| !is_one_of(folder, &COMMON_FOLDERS));
      tidy(folder.or(repo)?)
   };
   let name = is_one_of(stem, &COMMON_FILES).then(telling).flatten();
   name.or_else(|| tidy(stem))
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
   let shows_page = start.trim_ascii_start().starts_with(b"<");
   let why = if shows_page {
      Refusal::WebPage
   } else {
      Refusal::OtherFile
   };
   Err(why.of(name))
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
   pub fn of(before: Option<&PluginFacts>, to: Option<String>) -> Self {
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
      let name = display_name(&self.name);
      let versions = match &self.replaced {
         Exchanged::Nothing => return write!(f, "{name} is installed"),
         Exchanged::Bundled => {
            return write!(
               f,
               "{name} from your file replaces the one that came with Velacord"
            );
         },
         Exchanged::Installed { from, to } => from.as_ref().zip(to.as_ref()),
      };
      match versions {
         Some((from, to)) if from == to => write!(f, "{name} {to} is installed again"),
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
      let refused = |why: Refusal, links: &str| {
         for link in links.split(' ') {
            assert_eq!(told(link), format!("{link}: {why}"));
         }
      };
      refused(
         Refusal::BadLink,
         "ftp://files.example/pin.wasm http://files.example/pin.wasm https://files.example/ \
          https://files.example/pin https://files.example/pin.wasm.zip https://files.example/(!).wasm",
      );
      refused(
         Refusal::BadLink,
         "https://raw.githubusercontent.com/ada/pins \
          https://raw.githubusercontent.com/ada/pins/refs/tags/v2",
      );
      refused(
         Refusal::GitHubPage,
         "https://GitHub.com/ada https://github.com/ada/pins/releases \
          https://github.com/ada/pins/blob/main",
      );
   }

   #[test]
   fn only_components_are_plugins() {
      assert!(check("p", b"\0asm\x0d\0\x01\0").is_ok());
      for (code, expected) in [
         (&b"\xEF\xBB\xBF <!DOCTYPE html>"[..], Refusal::WebPage),
         (b"phoenix.log('hi');", Refusal::OtherFile),
         (b"", Refusal::OtherFile),
      ] {
         let Err(Error::Refused {
            what: name,
            why: problem,
         }) = check("p", code)
         else {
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
         (Exchanged::Nothing, "DM Test is installed"),
         (
            Exchanged::Bundled,
            "DM Test from your file replaces the one that came with Velacord",
         ),
         (updated(version("1"), version("2")), "Updated DM Test 1 → 2"),
         (
            updated(version("2"), version("2")),
            "DM Test 2 is installed again",
         ),
         (updated(None, version("2")), "Updated DM Test"),
      ] {
         let name = "dm-test".to_owned();
         assert_eq!(Installed { name, replaced }.to_string(), expected);
      }
   }
}
