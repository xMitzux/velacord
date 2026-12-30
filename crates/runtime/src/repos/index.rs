use super::Download;
use crate::{
   Error,
   PluginSystems,
   shared::until,
   update::CatalogPlugin,
};

const LIMIT_KIB: usize = 1024;
const RELEASE: [&str; 2] = [
   "https://github.com/",
   "/releases/latest/download/external.json",
];

fn on_github<'a>(names: impl Iterator<Item = &'a str>) -> Option<String> {
   let is_name = |name: &str| {
      let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
      !matches!(name, "" | "." | "..") && name.bytes().all(plain)
   };
   let names = names.collect::<Vec<_>>();
   let [owner, repo] = names[..] else {
      return None;
   };
   let [site, file] = RELEASE;
   let repo = repo.trim_end_matches(".git");
   (is_name(owner) && is_name(repo)).then(|| format!("{site}{owner}/{repo}{file}"))
}

pub fn link_to_index(input: &str) -> Result<String, Error> {
   let input = input.trim();
   let found = match input.strip_prefix("https://") {
      _ if input.contains(char::is_whitespace) => None,
      None => on_github(input.split('/')),
      Some(address) => {
         let (host, path) = address.split_once('/').unwrap_or((address, ""));
         let path = until(path, &['?', '#']);
         let names = path.split('/').filter(|name| !name.is_empty());
         let is_github = host.eq_ignore_ascii_case("github.com");
         let release = is_github.then(|| on_github(names)).flatten();
         release.or_else(|| (!host.is_empty()).then(|| input.to_owned()))
      },
   };
   found.ok_or_else(|| {
      let wanted = "use an https:// link to a list of plugins, or owner/repo from GitHub";
      format!("{input}: {wanted}").into()
   })
}

#[must_use]
pub fn label(url: &str) -> String {
   let [site, file] = RELEASE;
   let names = url
      .strip_prefix(site)
      .and_then(|rest| rest.strip_suffix(file));
   let short = names.filter(|names| names.matches('/').count() == 1);
   short.unwrap_or(url).to_owned()
}

#[derive(serde::Deserialize)]
struct Entry {
   name:        String,
   url:         Option<String>,
   format:      Option<String>,
   sha256:      Option<String>,
   #[serde(default)]
   platform:    PluginSystems,
   warning:     Option<String>,
   risk:        Option<String>,
   #[serde(default)]
   description: String,
}

fn names_a_script(url: &str) -> bool {
   let ending = until(url, &['?', '#']).rsplit_once('.');
   let ending = ending.map(|(_, ending)| ending);
   ending.is_some_and(|ending| ending.eq_ignore_ascii_case("js"))
}

impl Entry {
   fn listed_in(self, index: &str) -> Result<CatalogPlugin, String> {
      let Self { name, url, .. } = self;
      let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_".contains(&byte);
      if !(1..=64).contains(&name.len()) || !name.bytes().all(plain) {
         return Err(format!("{name:?} can't be the name of a plugin"));
      }
      let url = url.as_deref().map(str::trim);
      let is_script =
         self.format.is_some_and(|format| format != "wasm") || url.is_some_and(names_a_script);
      if is_script {
         return Err(format!("{name} doesn't come as a .wasm file"));
      }
      let file = url.map_or_else(|| format!("{name}.wasm"), str::to_owned);
      let url = crate::fetch::resolve(index, &file);
      if !url.starts_with("https://") {
         return Err(format!("{name} has a link without https://: {url}"));
      }
      let sha256 = self.sha256.map(|hash| hash.trim().to_ascii_lowercase());
      let is_hash =
         |hash: &str| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit());
      if let Some(hash) = sha256.as_deref().filter(|hash| !is_hash(hash)) {
         return Err(format!("{name} has a SHA-256 that isn't one: {hash:?}"));
      }
      Ok(CatalogPlugin {
         name,
         platform: self.platform,
         download: Some(Download { url, sha256 }),
         repo: Some(index.to_owned()),
         warning: self.warning.filter(|warning| !warning.is_empty()),
         risk: self.risk.filter(|risk| !risk.trim().is_empty()),
         description: self.description,
      })
   }
}

pub fn parse_index(index: &str, body: &[u8]) -> Result<Vec<CatalogPlugin>, String> {
   if body.len() > LIMIT_KIB << 10 {
      return Err(format!("the list is bigger than {LIMIT_KIB} KiB"));
   }
   let entries: Vec<Entry> = serde_json::from_slice(body)
      .map_err(|error| format!("this isn't a list of plugins: {error}"))?;
   let mut found: Vec<CatalogPlugin> = Vec::with_capacity(entries.len());
   for entry in entries {
      let problem = match entry.listed_in(index) {
         Ok(plugin) if found.iter().all(|other| other.name != plugin.name) => {
            found.push(plugin);
            continue;
         },
         Ok(plugin) => format!("{} is in there more than once", plugin.name),
         Err(problem) => problem,
      };
      log::info!("trouble with plugin list {index}: {problem}");
   }
   Ok(found)
}

pub(super) fn fetch(url: &str) -> Result<Vec<CatalogPlugin>, String> {
   match crate::fetch::get(url) {
      Ok(body) => parse_index(url, &body),
      Err(error) => Err(error.to_string()),
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const INDEX: &str = "https://plugins.example.org/list/index.json";

   #[test]
   fn an_address_is_a_link_or_a_github_name() {
      let release = "https://github.com/some-one/my.plugins/releases/latest/download/external.json";
      for input in [
         "some-one/my.plugins",
         " some-one/my.plugins.git\n",
         "https://github.com/some-one/my.plugins",
         "https://GitHub.com//some-one/my.plugins.git/?tab=readme#top",
         release,
      ] {
         assert_eq!(link_to_index(input).unwrap(), release, "{input}");
      }
      for link in [
         INDEX,
         "https://github.com/some-one",
         "https://github.com/a/b/raw/c.json",
      ] {
         assert_eq!(link_to_index(link).unwrap(), link);
         assert_eq!(label(link), link);
      }
      assert_eq!(label(release), "some-one/my.plugins");
      for bad in [
         "",
         "one",
         "http://a.b/c",
         "a/b/c",
         "../b",
         "a/",
         "/b",
         "a b/c",
         "https://",
         "https:///a",
      ] {
         let error = link_to_index(bad).unwrap_err().to_string();
         assert!(
            error.starts_with(&format!("{bad}: use an https://")),
            "{error}"
         );
      }
   }

   #[test]
   fn an_entry_says_where_its_file_is() {
      let hash = "0aF".repeat(22)[..64].to_owned();
      let body = serde_json::json!([
         { "name": "one", "description": "First", "warning": "" },
         { "name": "two", "format": "wasm", "warning": "Loud", "risk": "Loud too", "platform": ["windows"] },
         { "name": "three", "url": "files/three.WASM?raw=1", "sha256": format!(" {hash} ") },
         { "name": "four", "url": "https://cdn.example.org/4", "sha256": null },
      ]);
      let found = parse_index(INDEX, body.to_string().as_bytes()).unwrap();
      let files = found.iter().map(|plugin| {
         assert_eq!(plugin.repo.as_deref(), Some(INDEX));
         let Download { url, sha256 } = plugin.download.clone().unwrap();
         (url, sha256)
      });
      let near = |file: &str| format!("https://plugins.example.org/list/{file}");
      assert_eq!(files.collect::<Vec<_>>(), [
         (near("one.wasm"), None),
         (near("two.wasm"), None),
         (
            near("files/three.WASM?raw=1"),
            Some(hash.to_ascii_lowercase())
         ),
         ("https://cdn.example.org/4".to_owned(), None),
      ]);
      assert_eq!(found[0].description, "First");
      assert_eq!([&found[0].warning, &found[1].warning], [
         &None,
         &Some("Loud".to_owned())
      ]);
      assert_eq!([&found[0].risk, &found[1].risk], [
         &None,
         &Some("Loud too".to_owned())
      ]);
      assert!(found[0].platform.unrestricted() && !found[1].platform.unrestricted());
   }

   #[test]
   fn an_entry_that_does_not_fit_is_left_out() {
      let long = "x".repeat(65);
      let body = serde_json::json!([
         { "name": "../up" },
         { "name": "" },
         { "name": long },
         { "name": "open", "url": "http://plugins.example.org/open.wasm" },
         { "name": "hash", "sha256": "12" },
         { "name": "script", "url": "https://cdn.example.org/4.JS?x=y.wasm" },
         { "name": "script", "format": "js" },
         { "name": "good" },
         { "name": "good", "url": "again.wasm" },
      ]);
      let found = parse_index(INDEX, body.to_string().as_bytes()).unwrap();
      assert_eq!(
         found.iter().map(|plugin| &plugin.name).collect::<Vec<_>>(),
         ["good"]
      );
      assert!(
         found[0]
            .download
            .as_ref()
            .unwrap()
            .url
            .ends_with("/good.wasm")
      );
   }

   #[test]
   fn a_page_that_is_no_list_is_refused() {
      let huge = " ".repeat((LIMIT_KIB << 10) - 1);
      assert!(parse_index(INDEX, format!("{huge}[]").as_bytes()).is_err());
      assert!(parse_index(INDEX, format!("[]{}", &huge[1..]).as_bytes()).is_ok());
      for body in ["", "<html>", "{}", r#"[{"description": "x"}]"#] {
         assert!(parse_index(INDEX, body.as_bytes()).is_err(), "{body}");
      }
   }
}
