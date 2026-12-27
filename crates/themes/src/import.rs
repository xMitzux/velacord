use std::{
   fs,
   io,
   path::Path,
   str,
};

use crate::{
   ThemeSpec,
   files,
   valid_theme_file,
};

pub const MAX_THEME_BYTES: usize = 1 << 20;
const LONGEST_NAME: usize = 64;

#[derive(Debug, flub::Error)]
pub enum ImportError {
   #[error("the theme is larger than {MAX_THEME_BYTES} bytes")]
   TooLarge,
   #[error("the theme is not UTF-8 text")]
   NotUtf8,
   #[error("{reason}")]
   Invalid { reason: String },
   #[error("the theme sets no colors Velacord can apply")]
   NoColors,
   #[error("{file} is not a theme file name")]
   BadName { file: String },
   #[error("{doing} {file}: {source}")]
   Disk {
      doing:  &'static str,
      file:   String,
      #[source]
      source: io::Error,
   },
}

#[derive(Debug)]
pub struct Imported {
   pub file: String,
   pub text: String,
   pub spec: ThemeSpec,
}

fn last_part(address: &str) -> &str {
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
      .take(LONGEST_NAME)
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

pub fn prepare(address: &str, bytes: &[u8]) -> Result<Imported, ImportError> {
   if bytes.len() > MAX_THEME_BYTES {
      return Err(ImportError::TooLarge);
   }
   let text = str::from_utf8(bytes).map_err(|_| ImportError::NotUtf8)?;
   let name = last_part(address);
   let spec =
      ThemeSpec::parse_file(name, text).map_err(|reason| ImportError::Invalid { reason })?;
   if !spec.is_active() {
      return Err(ImportError::NoColors);
   }
   Ok(Imported {
      file: file_name(name, &spec.meta.name),
      text: text.to_owned(),
      spec,
   })
}

fn on_disk<T>(
   folder: &Path,
   file: &str,
   doing: &'static str,
   work: impl FnOnce(&Path) -> io::Result<T>,
) -> Result<T, ImportError> {
   if !valid_theme_file(file) {
      return Err(ImportError::BadName {
         file: file.to_owned(),
      });
   }
   work(&folder.join(file)).map_err(|source| {
      ImportError::Disk {
         doing,
         file: file.to_owned(),
         source,
      }
   })
}

pub fn save(folder: &Path, theme: &Imported) -> Result<bool, ImportError> {
   on_disk(folder, &theme.file, "saving", |path| {
      let replaced = path.is_file();
      files::replace(path, &theme.text).map(|()| replaced)
   })
}

pub fn delete(folder: &Path, file: &str) -> Result<(), ImportError> {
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
         (&long, "", &format!("{}.theme.css", &long[..LONGEST_NAME])),
         (
            &format!("{}_-_b", &long[..LONGEST_NAME - 2]),
            "",
            &format!("{}.theme.css", &long[..LONGEST_NAME - 2]),
         ),
      ] {
         let file = file_name(last_part(address), title);
         assert_eq!(file, expected, "{address:?}");
         assert!(valid_theme_file(&file), "{file}");
      }
   }

   #[test]
   fn only_a_real_theme_comes_in() {
      let refused = |name: &str, bytes: &[u8]| prepare(name, bytes).unwrap_err().to_string();
      assert_eq!(
         refused("a.css", b"body { color: red }"),
         "the theme sets no colors Velacord can apply"
      );
      assert_eq!(
         refused("a.css", &[0xFF, 0xFE]),
         "the theme is not UTF-8 text"
      );
      assert_eq!(
         refused("a.css", &vec![b' '; MAX_THEME_BYTES + 1]),
         "the theme is larger than 1048576 bytes"
      );
      assert!(refused("a.json", b"{").starts_with("invalid theme json"));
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
