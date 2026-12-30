use std::{
   fs,
   io,
   path::Path,
   str,
};

use crate::{
   ThemePlan,
   files,
   is_theme_file,
};

pub const THEME_LIMIT: usize = 1 << 20;
const LETTERS_PER_NAME: usize = 64;

#[derive(Debug, flub::Error)]
#[error("{0}")]
pub struct ImportTrouble(String);

#[derive(Debug)]
pub struct LoadTheme {
   pub file: String,
   pub text: String,
   pub spec: ThemePlan,
}

fn ending_of(address: &str) -> &str {
   let path = address.split(['?', '#']).next().unwrap_or_default();
   path.rsplit(['/', '\\']).next().unwrap_or_default()
}

fn slug(text: &str) -> Option<String> {
   let mut slug = String::new();
   for c in text.chars() {
      match c {
         '-' | ' ' | '.' if !slug.is_empty() && !slug.ends_with('-') => slug.push('-'),
         _ if c == '_' || c.is_alphanumeric() => slug.push(c),
         _ => {},
      }
   }
   let short: String = slug
      .trim_matches(['-', '_'])
      .chars()
      .take(LETTERS_PER_NAME)
      .collect();
   Some(short.trim_end_matches(['-', '_']).to_owned()).filter(|slug| !slug.is_empty())
}

fn file_name(name: &str, title: &str) -> String {
   let lower = name.to_ascii_lowercase();
   let plain = lower
      .strip_suffix(".json")
      .or_else(|| lower.strip_suffix(".css"));
   let plain = plain.map_or(lower.as_str(), |plain| {
      plain.strip_suffix(".theme").unwrap_or(plain)
   });
   let stem = slug(&name[..plain.len()]).or_else(|| slug(title));
   let kind = if lower.ends_with(".json") {
      "json"
   } else {
      "css"
   };
   format!("{}.theme.{kind}", stem.as_deref().unwrap_or("theme"))
}

pub fn prepare(address: &str, bytes: &[u8]) -> Result<LoadTheme, ImportTrouble> {
   let refused = |why: &str| ImportTrouble(format!("the theme {why}"));
   if bytes.len() > THEME_LIMIT {
      return Err(refused(&format!("holds more than {THEME_LIMIT} bytes")));
   }
   let text = str::from_utf8(bytes).map_err(|_| refused("has bytes that aren't UTF-8"))?;
   let name = ending_of(address);
   let spec = ThemePlan::parse_file(name, text).map_err(ImportTrouble)?;
   if !spec.is_active() {
      return Err(refused("has no colors that work in Velacord"));
   }
   Ok(LoadTheme {
      file: file_name(name, &spec.meta.name),
      text: text.to_owned(),
      spec,
   })
}

fn on_disk<T>(
   folder: &Path,
   file: &str,
   doing: &str,
   work: impl FnOnce(&Path) -> io::Result<T>,
) -> Result<T, ImportTrouble> {
   if !is_theme_file(file) {
      return Err(ImportTrouble(format!(
         "{file} can't be the file of a theme"
      )));
   }
   work(&folder.join(file)).map_err(|err| ImportTrouble(format!("{doing} {file}: {err}")))
}

pub fn save(folder: &Path, theme: &LoadTheme) -> Result<bool, ImportTrouble> {
   on_disk(folder, &theme.file, "saving", |path| {
      let replaced = path.is_file();
      files::replace(path, &theme.text).map(|()| replaced)
   })
}

pub fn delete(folder: &Path, file: &str) -> Result<(), ImportTrouble> {
   on_disk(folder, file, "deleting", |path| fs::remove_file(path))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn any_address_becomes_a_safe_file_name() {
      let long = "a".repeat(300);
      for (address, title, expected) in [
         (
            "https://x.dev/a/b/nord.theme.css?raw=1#top",
            "",
            "nord.theme.css",
         ),
         ("C:\\Users\\me\\My Theme.css", "", "My-Theme.theme.css"),
         ("solar.v2.THEME.JSON", "", "solar-v2.theme.json"),
         ("../../etc.css", "Fallback", "etc.theme.css"),
         (".css", "Catppuccin Mocha", "Catppuccin-Mocha.theme.css"),
         ("--.css", "!!!", "theme.theme.css"),
         ("", "", "theme.theme.css"),
         ("main", "", "main.theme.css"),
         ("日本 - x\0y.css", "", "日本-xy.theme.css"),
         (
            &long,
            "",
            &format!("{}.theme.css", &long[..LETTERS_PER_NAME]),
         ),
         (
            &format!("{}_-_b", &long[..LETTERS_PER_NAME - 2]),
            "",
            &format!("{}.theme.css", &long[..LETTERS_PER_NAME - 2]),
         ),
      ] {
         let file = file_name(ending_of(address), title);
         assert_eq!(file, expected, "{address:?}");
         assert!(is_theme_file(&file), "{file}");
      }
   }

   #[test]
   fn only_a_real_theme_comes_in() {
      let refused = |name: &str, bytes: &[u8]| prepare(name, bytes).unwrap_err().to_string();
      assert_eq!(
         refused("a.css", b"body { color: red }"),
         "the theme has no colors that work in Velacord"
      );
      assert_eq!(
         refused("a.css", &[0xFF, 0xFE]),
         "the theme has bytes that aren't UTF-8"
      );
      assert_eq!(
         refused("a.css", &vec![b' '; THEME_LIMIT + 1]),
         "the theme holds more than 1048576 bytes"
      );
      assert!(refused("a.json", b"{").starts_with("this theme isn't JSON"));
      assert!(
         refused(
            "a.json",
            br##"{"spec":2,"semanticColors":{"TEXT_NORMAL":["#fff"]}}"##
         )
         .contains("no colors")
      );
      let nord = prepare(
         "nord.json",
         br##"{"name":"Nord","tokens":{"bg-primary":"#2e3440"}}"##,
      )
      .unwrap();
      assert_eq!(
         (nord.file.as_str(), nord.spec.meta.name.as_str()),
         ("nord.theme.json", "Nord")
      );
   }
}
