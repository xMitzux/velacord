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
      Knob,
      Picked,
   },
   variables::{
      self,
      Values,
   },
};

pub const DARKEST_GROUND: &str = "background-base-lowest";
pub const RADIUS_SCALE: &str = "--radius-scale";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LightOrDark {
   Dark,
   Light,
}

impl LightOrDark {
   pub(crate) fn named(name: &str) -> Option<Self> {
      [("dark", Self::Dark), ("light", Self::Light)]
         .into_iter()
         .find_map(|(known, mode)| name.eq_ignore_ascii_case(known).then_some(mode))
   }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeAbout {
   pub name:        String,
   pub mode:        Option<LightOrDark>,
   pub version:     Option<String>,
   pub author:      Option<String>,
   pub description: Option<String>,
   pub params:      Vec<Knob>,
   pub source:      Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemePlan {
   pub meta:         ThemeAbout,
   pub root:         Values,
   pub dark:         Values,
   pub light:        Values,
   pub radius_scale: Option<f32>,
   pub has_shader:   bool,
   pub picked:       Picked,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FinalPalette {
   pub mode:         LightOrDark,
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
   mode:         Option<LightOrDark>,
   tokens:       Values,
   dark_tokens:  Values,
   light_tokens: Values,
   radius_scale: Option<f32>,
   shaders:      BTreeMap<String, String>,
   params:       Vec<Knob>,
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

impl From<Manifest> for ThemePlan {
   fn from(manifest: Manifest) -> Self {
      let mut params = Vec::new();
      params::add(&mut params, manifest.params);
      let meta = ThemeAbout {
         params,
         mode: manifest.mode,
         name: manifest.name,
         source: manifest.source,
         version: manifest.version,
         author: manifest.author,
         description: manifest.description,
      };
      Self {
         meta,
         root: as_variables(manifest.tokens),
         dark: as_variables(manifest.dark_tokens),
         light: as_variables(manifest.light_tokens),
         radius_scale: manifest.radius_scale.and_then(sane_radius),
         has_shader: manifest.shaders.contains_key("background"),
         picked: Picked::new(),
      }
   }
}

impl ThemePlan {
   #[must_use]
   pub fn read_css(css: &str) -> Self {
      let mut theme = css::read(css);
      theme.radius_scale = radius_scale(&theme.root);
      theme
   }

   pub fn parse_file(name: &str, text: &str) -> Result<Self, String> {
      if !name.to_ascii_lowercase().ends_with(".json") {
         return Ok(Self::read_css(text));
      }
      let manifest = serde_json::from_str::<Manifest>(text);
      manifest
         .map(Self::from)
         .map_err(|err| format!("this theme isn't JSON: {err}"))
   }

   #[must_use]
   pub fn using_picked(self, picked: Picked) -> Self {
      Self { picked, ..self }
   }

   #[must_use]
   pub fn understands_params(&self) -> bool {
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
   pub fn resolve(&self, seen: LightOrDark) -> FinalPalette {
      let mode = self.meta.mode.unwrap_or(seen);
      let mut written = self.root.clone();
      written.extend(match mode {
         LightOrDark::Dark => self.dark.clone(),
         LightOrDark::Light => self.light.clone(),
      });
      written.extend(
         self
            .meta
            .params
            .iter()
            .map(|param| (param.variable(), param.css(&self.picked))),
      );
      let values = variables::resolve(&written);
      FinalPalette {
         mode,
         tokens: palette::tokens(&values, mode),
         radius_scale: radius_scale(&values).or(self.radius_scale),
      }
   }

   #[must_use]
   pub fn is_active(&self) -> bool {
      [LightOrDark::Dark, LightOrDark::Light]
         .into_iter()
         .any(|mode| self.resolve(mode).is_active())
   }
}

impl FinalPalette {
   #[must_use]
   pub fn is_active(&self) -> bool {
      self.radius_scale.is_some() || !self.tokens.is_empty()
   }

   #[must_use]
   pub fn opaque(&self, behind: Color) -> Self {
      let ground = self
         .tokens
         .get(DARKEST_GROUND)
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

   fn token(theme: &ThemePlan, mode: LightOrDark, name: &str) -> Color {
      theme.resolve(mode).tokens[name]
   }

   #[test]
   fn dark_and_light_change_the_same_variables() {
      let theme = ThemePlan::read_css(
         ":root { --base: #cba6f7; --accent: var(--base); --radius-scale: 125%; }
          .theme-dark { --background-base-low: #191928 !important; }
          .theme-light { --accent: var(--missing, #8839ef); --radius-scale: 9; }",
      );
      let (dark, light) = (
         theme.resolve(LightOrDark::Dark),
         theme.resolve(LightOrDark::Light),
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
      let text = json!({
         "name": "Harbour",
         "mode": "light",
         "radius_scale": 7,
         "shaders": { "background": "" },
         "params": [
            { "name": "sail", "kind": "color", "default": "#e0b050" },
            { "name": "two words", "kind": "switch", "default": false },
         ],
         "tokens": { "--accent": "teal", " BG-Primary ": "#0b1f2a" },
         "light_tokens": { "accent": "var(--param-sail)" },
         "dark_tokens": { "accent": "maroon" },
      });
      let theme = ThemePlan::parse_file("HARBOUR.Theme.Json", &text.to_string()).unwrap();
      assert_eq!(theme.meta.name, "Harbour");
      assert_eq!(theme.meta.params.len(), 1, "a name has no spaces");
      assert_eq!(theme.radius_scale, None, "7 is too round");
      assert!(theme.has_shader && theme.understands_params());

      let picked = theme
         .clone()
         .using_picked(Picked::from([("sail".to_owned(), json!("#fff"))]));
      for (theme, name, expected) in [
         (&theme, "background-base-low", 0x0B1F_2AFF),
         (&theme, "background-brand", 0xE0B0_50FF),
         (&picked, "background-brand", 0xFFFF_FFFF),
      ] {
         let color = token(theme, LightOrDark::Dark, name).to_rgba_u32();
         assert_eq!(color, expected, "{name}: {color:#010x}");
      }
      let broken = ThemePlan::parse_file("a.theme.json", "nothing").unwrap_err();
      assert!(broken.starts_with("this theme isn't JSON: "), "{broken}");
   }

   #[test]
   fn css_on_top_wins_but_keeps_the_name() {
      let under =
         ThemePlan::read_css("/* @name Under */ :root { --a: red; --b: red; --radius-scale: 1 }");
      let over = ThemePlan::read_css("/* @name Over\n@mode light */ --b: blue; --radius-scale: 2;");
      let both = under.merge(&over);
      assert_eq!(
         (both.meta.name.as_str(), both.meta.mode, both.radius_scale),
         ("Under", Some(LightOrDark::Light), Some(2.0))
      );
      assert_eq!(
         (both.root["--a"].as_str(), both.root["--b"].as_str()),
         ("red", "blue")
      );
      assert_eq!(over.merge(&under).meta.mode, Some(LightOrDark::Light));
      assert_eq!(ThemePlan::default().merge(&under), under);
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
         assert_eq!(ThemePlan::read_css(css).is_active(), active, "{css}");
      }
   }

   #[test]
   fn see_through_colors_land_on_the_lowest_background() {
      let solid = |css: &str| {
         ThemePlan::read_css(css)
            .resolve(LightOrDark::Dark)
            .opaque(Color::rgb(0, 0, 0))
            .tokens
      };
      let tokens = solid(
         "--background-base-lowest: #20406080; --a: #ffffff00; --b: #ff0000; --c: #ffffff80;",
      );
      let ground = Color::rgb(0x20, 0x40, 0x60);
      assert_eq!(
         (tokens[DARKEST_GROUND], tokens["a"], tokens["b"]),
         (ground, ground, Color::rgb(255, 0, 0))
      );
      assert_eq!(tokens["c"], Color::rgb(0x90, 0xA0, 0xB0));
      assert_eq!(solid("--c: #ffffff80;")["c"], Color::rgb(0x80, 0x80, 0x80));
   }
}
