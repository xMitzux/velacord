use std::{
   collections::BTreeMap,
   fs,
   io,
   path::{
      Path,
      PathBuf,
   },
};

use serde::{
   Deserialize,
   Serialize,
};

use crate::{
   Picked,
   ThemeMeta,
   ThemeSpec,
   files,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
   #[serde(skip_serializing_if = "Option::is_none")]
   pub active:    Option<String>,
   #[serde(skip_serializing_if = "String::is_empty")]
   pub quick_css: String,
   #[serde(skip_serializing_if = "BTreeMap::is_empty")]
   pub settings:  BTreeMap<String, Picked>,
}

impl ThemeConfig {
   #[must_use]
   pub fn picked(&self, file: &str) -> Picked {
      self.settings.get(file).cloned().unwrap_or_default()
   }
}

#[derive(Clone, Debug, PartialEq)]
pub struct InstalledTheme {
   pub file: String,
   pub meta: ThemeMeta,
}

fn stem(file: &str) -> Option<&str> {
   [".theme.css", ".theme.json"]
      .into_iter()
      .find_map(|ending| {
         let (stem, end) = file.split_at_checked(file.len().checked_sub(ending.len())?)?;
         end.eq_ignore_ascii_case(ending).then_some(stem)
      })
}

#[must_use]
pub fn valid_theme_file(file: &str) -> bool {
   let stays_in_its_folder = !file.contains(['/', '\\', ':', '\0']) && !file.contains("..");
   stays_in_its_folder && !file.starts_with('.') && stem(file).is_some()
}

fn find_in(home: &Path, file: &str) -> Option<PathBuf> {
   fs::canonicalize(home.join(file))
      .ok()
      .filter(|path| path.starts_with(home) && path.is_file())
}

pub fn read_contained_theme(folder: &Path, file: &str) -> Result<String, String> {
   if !valid_theme_file(file) {
      return Err(format!("invalid theme file {file}"));
   }
   let home = fs::canonicalize(folder).map_err(|err| format!("reading themes dir: {err}"))?;
   let path = find_in(&home, file).ok_or_else(|| format!("no theme {file}"))?;
   fs::read_to_string(path).map_err(|err| format!("reading {file}: {err}"))
}

#[must_use]
pub fn list_themes(folder: &Path) -> Vec<InstalledTheme> {
   let Ok((home, entries)) =
      fs::canonicalize(folder).and_then(|home| Ok((home.clone(), fs::read_dir(home)?)))
   else {
      return Vec::new();
   };
   let names = entries
      .flatten()
      .filter_map(|entry| entry.file_name().into_string().ok());
   let mut themes: Vec<InstalledTheme> = names
      .filter(|file| valid_theme_file(file))
      .filter_map(|file| {
         let text = fs::read_to_string(find_in(&home, &file)?).unwrap_or_default();
         let mut meta = ThemeSpec::parse_file(&file, &text).unwrap_or_default().meta;
         if meta.name.is_empty() {
            stem(&file)?.clone_into(&mut meta.name);
         }
         Some(InstalledTheme { file, meta })
      })
      .collect();
   themes.sort_by(|a, b| a.file.cmp(&b.file));
   themes
}

#[must_use]
pub fn load_config(path: &Path) -> ThemeConfig {
   let saved = fs::read(path)
      .ok()
      .and_then(|json| serde_json::from_slice(&json).ok());
   saved.unwrap_or_default()
}

pub fn save_config(path: &Path, config: &ThemeConfig) -> io::Result<()> {
   files::replace(path, &serde_json::to_string_pretty(config)?)
}

#[must_use]
pub fn load_active_spec(folder: &Path, config: &ThemeConfig) -> Option<ThemeSpec> {
   let chosen = config.active.as_ref().and_then(|file| {
      let theme = ThemeSpec::parse_file(file, &read_contained_theme(folder, file).ok()?).ok()?;
      Some(theme.with_picked(config.picked(file)))
   });
   let quick = Some(config.quick_css.as_str())
      .filter(|css| !css.trim().is_empty())
      .map(ThemeSpec::parse_css);
   let theme = match (chosen, quick) {
      (Some(chosen), Some(quick)) => chosen.merge(&quick),
      (chosen, quick) => chosen.or(quick)?,
   };
   theme.is_active().then_some(theme)
}

#[cfg(test)]
mod tests {
   use std::{
      env,
      process,
   };

   use serde_json::json;

   use super::*;
   use crate::{
      Color,
      ThemeMode,
      import,
   };

   fn in_folder(name: &str, test: impl FnOnce(&Path)) {
      let folder = env::temp_dir().join(format!("velacord-themes-{name}-{}", process::id()));
      fs::create_dir_all(folder.join("themes")).unwrap();
      test(&folder);
      fs::remove_dir_all(&folder).unwrap();
   }

   #[test]
   fn a_theme_file_is_a_plain_name() {
      for file in [
         "a.theme.css",
         "Nord 2.theme.json",
         "UPPER.THEME.CSS",
         "日本.theme.css",
      ] {
         assert!(valid_theme_file(file), "{file}");
      }
      for file in [
         "",
         ".theme.css",
         "a.css",
         "../a.theme.css",
         "b/a.theme.css",
         "c:a.theme.css",
         "a..theme.css",
         "日.css",
      ] {
         assert!(!valid_theme_file(file), "{file}");
      }
   }

   #[test]
   fn themes_come_sorted_and_with_a_name() {
      in_folder("list", |folder| {
         let themes = folder.join("themes");
         for (file, text) in [
            ("b.theme.css", "/* @name Bee */"),
            ("a.theme.json", "{ broken"),
            ("notes.txt", "/* @name Notes */"),
         ] {
            fs::write(themes.join(file), text).unwrap();
         }
         fs::create_dir(themes.join("folder.theme.css")).unwrap();
         let listed = list_themes(&themes);
         let names: Vec<_> = listed
            .iter()
            .map(|theme| (theme.file.as_str(), theme.meta.name.as_str()))
            .collect();
         assert_eq!(names, [("a.theme.json", "a"), ("b.theme.css", "Bee")]);
         assert_eq!(list_themes(&folder.join("nowhere")), []);
         let read = |file| read_contained_theme(&themes, file);
         assert_eq!(read("b.theme.css").unwrap(), "/* @name Bee */");
         assert_eq!(read("c.theme.css").unwrap_err(), "no theme c.theme.css");
         assert_eq!(
            read("folder.theme.css").unwrap_err(),
            "no theme folder.theme.css"
         );
         assert_eq!(read("../a").unwrap_err(), "invalid theme file ../a");
      });
   }

   #[test]
   fn the_chosen_theme_comes_back_with_its_settings() {
      in_folder("active", |folder| {
         let (themes, file) = (folder.join("themes"), folder.join("deep/themes.json"));
         let css =
            "/* @param bg color #282a36 */ :root { --bg-primary: var(--param-bg); --a: red }";
         fs::write(themes.join("ink.theme.css"), css).unwrap();
         assert_eq!(load_config(&file), ThemeConfig::default());
         let mut config = ThemeConfig {
            active:    Some("ink.theme.css".to_owned()),
            quick_css: "--a: blue;".to_owned(),
            settings:  BTreeMap::from([(
               "ink.theme.css".to_owned(),
               Picked::from([("bg".to_owned(), json!("#101010"))]),
            )]),
         };
         save_config(&file, &config).unwrap();
         assert_eq!(load_config(&file), config);
         let tokens = load_active_spec(&themes, &config)
            .unwrap()
            .resolve(ThemeMode::Dark)
            .tokens;
         assert_eq!(
            (tokens["background-base-low"], tokens["a"]),
            (Color::rgb(16, 16, 16), Color::rgb(0, 0, 255))
         );
         config.active = Some("gone.theme.css".to_owned());
         assert_eq!(
            load_active_spec(&themes, &config)
               .unwrap()
               .resolve(ThemeMode::Dark)
               .tokens
               .len(),
            1
         );
         config.quick_css.clear();
         assert_eq!(load_active_spec(&themes, &config), None);
         save_config(&file, &ThemeConfig::default()).unwrap();
         assert_eq!(fs::read_to_string(&file).unwrap(), "{}");
         assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
         fs::write(&file, "{ broken").unwrap();
         assert_eq!(load_config(&file), ThemeConfig::default());
      });
   }

   #[test]
   fn an_import_is_saved_replaced_and_deleted() {
      in_folder("import", |folder| {
         let themes = folder.join("fresh");
         let theme = import::prepare("https://x.dev/dracula.css?raw=1", b"--a: red").unwrap();
         assert_eq!(theme.file, "dracula.theme.css");
         assert!(!import::save(&themes, &theme).unwrap());
         assert!(import::save(&themes, &theme).unwrap());
         assert_eq!(
            read_contained_theme(&themes, &theme.file).unwrap(),
            "--a: red"
         );
         let bad = import::delete(&themes, "../themes.json").unwrap_err();
         assert_eq!(bad.to_string(), "../themes.json is not a theme file name");
         import::delete(&themes, &theme.file).unwrap();
         assert_eq!(list_themes(&themes), []);
         let gone = import::delete(&themes, &theme.file)
            .unwrap_err()
            .to_string();
         assert!(gone.starts_with("deleting dracula.theme.css: "), "{gone}");
      });
   }
}
