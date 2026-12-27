use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{
   color::{
      self,
      Color,
   },
   css,
   palette,
   params::{
      self,
      Param,
      Picked,
   },
   variables::{
      self,
      Values,
   },
};

pub const LOWEST_BACKGROUND: &str = "background-base-lowest";
pub const RADIUS_SCALE: &str = "--radius-scale";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
   Dark,
   Light,
}

impl ThemeMode {
   pub(crate) fn named(name: &str) -> Option<Self> {
      [("dark", Self::Dark), ("light", Self::Light)]
         .into_iter()
         .find_map(|(known, mode)| name.eq_ignore_ascii_case(known).then_some(mode))
   }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeMeta {
   pub name:        String,
   pub description: Option<String>,
   pub author:      Option<String>,
   pub version:     Option<String>,
   pub source:      Option<String>,
   pub mode:        Option<ThemeMode>,
   pub params:      Vec<Param>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeSpec {
   pub meta:         ThemeMeta,
   pub root:         Values,
   pub dark:         Values,
   pub light:        Values,
   pub radius_scale: Option<f32>,
   pub has_shader:   bool,
   pub picked:       Picked,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedPalette {
   pub mode:         ThemeMode,
   pub tokens:       BTreeMap<String, Color>,
   pub radius_scale: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Manifest {
   name:         String,
   description:  Option<String>,
   author:       Option<String>,
   version:      Option<String>,
   source:       Option<String>,
   mode:         Option<ThemeMode>,
   tokens:       Values,
   dark_tokens:  Values,
   light_tokens: Values,
   radius_scale: Option<f32>,
   shaders:      BTreeMap<String, String>,
   params:       Vec<Param>,
}

fn sane_radius(scale: f32) -> Option<f32> {
   (0.0..=2.5).contains(&scale).then_some(scale)
}

fn radius_scale(values: &Values) -> Option<f32> {
   let (scale, unit) = color::number(values.get(RADIUS_SCALE)?.trim())?;
   sane_radius(if unit.starts_with('%') {
      scale / 100.0
   } else {
      scale
   })
}

fn as_variables(tokens: Values) -> Values {
   let name = |token: &str| {
      let token = token.trim().to_ascii_lowercase();
      if token.starts_with("--") {
         token
      } else {
         format!("--{token}")
      }
   };
   tokens
      .into_iter()
      .map(|(token, value)| (name(&token), value.trim().to_owned()))
      .collect()
}

impl From<Manifest> for ThemeSpec {
   fn from(manifest: Manifest) -> Self {
      let mut params = Vec::new();
      params::add(&mut params, manifest.params);
      Self {
         meta:         ThemeMeta {
            name: manifest.name,
            description: manifest.description,
            author: manifest.author,
            version: manifest.version,
            source: manifest.source,
            mode: manifest.mode,
            params,
         },
         root:         as_variables(manifest.tokens),
         dark:         as_variables(manifest.dark_tokens),
         light:        as_variables(manifest.light_tokens),
         radius_scale: manifest.radius_scale.and_then(sane_radius),
         has_shader:   manifest.shaders.contains_key("background"),
         picked:       Picked::new(),
      }
   }
}

impl ThemeSpec {
   #[must_use]
   pub fn parse_css(css: &str) -> Self {
      let mut theme = css::read(css);
      theme.radius_scale = radius_scale(&theme.root);
      theme
   }

   pub fn parse_file(name: &str, text: &str) -> Result<Self, String> {
      if !name.to_ascii_lowercase().ends_with(".json") {
         return Ok(Self::parse_css(text));
      }
      let manifest = serde_json::from_str::<Manifest>(text);
      manifest
         .map(Self::from)
         .map_err(|err| format!("invalid theme json: {err}"))
   }

   #[must_use]
   pub fn with_picked(self, picked: Picked) -> Self {
      Self { picked, ..self }
   }

   #[must_use]
   pub fn reads_params(&self) -> bool {
      let mut values = [&self.root, &self.dark, &self.light]
         .into_iter()
         .flat_map(Values::values);
      !self.meta.params.is_empty() && values.any(|value| value.contains("--param-"))
   }

   #[must_use]
   pub fn merge(&self, over: &Self) -> Self {
      let mut both = self.clone();
      for (values, more) in [
         (&mut both.root, &over.root),
         (&mut both.dark, &over.dark),
         (&mut both.light, &over.light),
      ] {
         values.extend(more.clone());
      }
      if both.meta.name.is_empty() {
         both.meta.name.clone_from(&over.meta.name);
      }
      both.meta.mode = over.meta.mode.or(self.meta.mode);
      both.radius_scale = over.radius_scale.or(self.radius_scale);
      both.has_shader |= over.has_shader;
      both
   }

   #[must_use]
   pub fn resolve(&self, seen: ThemeMode) -> ResolvedPalette {
      let mode = self.meta.mode.unwrap_or(seen);
      let mut written = self.root.clone();
      written.extend(match mode {
         ThemeMode::Dark => self.dark.clone(),
         ThemeMode::Light => self.light.clone(),
      });
      written.extend(
         self
            .meta
            .params
            .iter()
            .map(|param| (param.variable(), param.css(&self.picked))),
      );
      let values = variables::resolve(&written);
      ResolvedPalette {
         mode,
         tokens: palette::tokens(&values, mode),
         radius_scale: radius_scale(&values).or(self.radius_scale),
      }
   }

   #[must_use]
   pub fn is_active(&self) -> bool {
      [ThemeMode::Dark, ThemeMode::Light]
         .into_iter()
         .any(|mode| self.resolve(mode).is_active())
   }
}

impl ResolvedPalette {
   #[must_use]
   pub fn is_active(&self) -> bool {
      self.radius_scale.is_some() || !self.tokens.is_empty()
   }

   #[must_use]
   pub fn opaque(&self, behind: Color) -> Self {
      let ground = self
         .tokens
         .get(LOWEST_BACKGROUND)
         .copied()
         .unwrap_or(behind)
         .with_alpha(u8::MAX);
      let mut solid = self.clone();
      for color in solid.tokens.values_mut() {
         *color = ground.mix(color.with_alpha(u8::MAX), f32::from(color.a) / 255.0);
      }
      solid
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   fn token(theme: &ThemeSpec, mode: ThemeMode, name: &str) -> Color {
      theme.resolve(mode).tokens[name]
   }

   #[test]
   fn dark_and_light_change_the_same_variables() {
      let theme = ThemeSpec::parse_css(
         ":root { --base: #cba6f7; --accent: var(--base); --radius-scale: 125%; }
          .theme-dark { --background-base-low: #191928 !important; }
          .theme-light { --accent: var(--missing, #8839ef); --radius-scale: 9; }",
      );
      let (dark, light) = (
         theme.resolve(ThemeMode::Dark),
         theme.resolve(ThemeMode::Light),
      );
      assert_eq!(
         dark.tokens["background-brand"],
         Color::rgb(0xCB, 0xA6, 0xF7)
      );
      assert_eq!(
         light.tokens["background-brand"],
         Color::rgb(0x88, 0x39, 0xEF)
      );
      assert_eq!(
         dark.tokens["background-base-low"],
         Color::rgb(0x19, 0x19, 0x28)
      );
      assert!(!light.tokens.contains_key("background-base-low"));
      assert_eq!(
         (dark.radius_scale, light.radius_scale),
         (Some(1.25), Some(1.25))
      );
   }

   #[test]
   fn a_manifest_reads_like_css() {
      let theme = ThemeSpec::parse_file(
         "Midnight.THEME.JSON",
         r##"{ "name": "Midnight", "mode": "light", "radius_scale": 3, "tokens": { " BG-Primary ": "#141825" },
              "dark_tokens": { "--accent": "red" }, "light_tokens": { "accent": "var(--param-ink)" },
              "shaders": { "background": "" }, "params": [
                 { "name": "ink", "kind": "color", "default": "#00f" },
                 { "name": "bad name", "kind": "switch", "default": true }
              ] }"##,
      )
      .unwrap();
      assert_eq!(
         (
            theme.meta.name.as_str(),
            theme.radius_scale,
            theme.has_shader
         ),
         ("Midnight", None, true)
      );
      assert_eq!((theme.meta.params.len(), theme.reads_params()), (1, true));
      assert_eq!(
         token(&theme, ThemeMode::Dark, "background-brand"),
         Color::rgb(0, 0, 255)
      );
      assert_eq!(
         token(&theme, ThemeMode::Dark, "background-base-low"),
         Color::rgb(0x14, 0x18, 0x25)
      );
      let picked = theme.with_picked(Picked::from([("ink".to_owned(), json!("#0f0"))]));
      assert_eq!(
         token(&picked, ThemeMode::Dark, "background-brand"),
         Color::rgb(0, 255, 0)
      );
      let broken = ThemeSpec::parse_file("a.theme.json", "{").unwrap_err();
      assert!(broken.starts_with("invalid theme json: EOF"), "{broken}");
   }

   #[test]
   fn css_on_top_wins_but_keeps_the_name() {
      let under =
         ThemeSpec::parse_css("/* @name Under */ :root { --a: red; --b: red; --radius-scale: 1 }");
      let over =
         ThemeSpec::parse_css("/* @name Over\n@mode light */ --b: blue; --radius-scale: 2;");
      let both = under.merge(&over);
      assert_eq!(
         (both.meta.name.as_str(), both.meta.mode, both.radius_scale),
         ("Under", Some(ThemeMode::Light), Some(2.0))
      );
      assert_eq!(
         (both.root["--a"].as_str(), both.root["--b"].as_str()),
         ("red", "blue")
      );
      assert_eq!(over.merge(&under).meta.mode, Some(ThemeMode::Light));
      assert_eq!(ThemeSpec::default().merge(&under), under);
   }

   #[test]
   fn a_theme_without_colors_is_not_active() {
      for (css, active) in [
         ("", false),
         ("body { color: red }", false),
         (":root { --radius-scale: 3 }", false),
         (":root { --radius-scale: 0.5px }", true),
         (".theme-light { --a: red }", true),
      ] {
         assert_eq!(ThemeSpec::parse_css(css).is_active(), active, "{css}");
      }
   }

   #[test]
   fn see_through_colors_land_on_the_lowest_background() {
      let solid = |css: &str| {
         ThemeSpec::parse_css(css)
            .resolve(ThemeMode::Dark)
            .opaque(Color::rgb(0, 0, 0))
            .tokens
      };
      let tokens = solid(
         "--background-base-lowest: #20406080; --a: #ffffff00; --b: #ff0000; --c: #ffffff80;",
      );
      let ground = Color::rgb(0x20, 0x40, 0x60);
      assert_eq!(
         (tokens[LOWEST_BACKGROUND], tokens["a"], tokens["b"]),
         (ground, ground, Color::rgb(255, 0, 0))
      );
      assert_eq!(tokens["c"], Color::rgb(0x90, 0xA0, 0xB0));
      assert_eq!(solid("--c: #ffffff80;")["c"], Color::rgb(0x80, 0x80, 0x80));
   }
}
