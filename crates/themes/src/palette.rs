use std::collections::BTreeMap;

use crate::{
   Color,
   LightOrDark,
   spec::RADIUS_SCALE,
   variables::Values,
};

const CHAT_BOX: &[&str] = &[
   "chat-input-container-background",
   "channeltextarea-background",
];
const SHORTHANDS: &str = "--bg-1 --bg-2 --bg-3 --bg-4 --bg-tertiary --bg-secondary --bg-primary \
                          --bg-elevated --accent --accent-color --accent-1 --accent-2 \
                          --ui-border-color --text-1 --text-2 --text-3 --text-4";

type Paint = (Color, &'static [&'static str]);

struct Theme<'v> {
   values: &'v Values,
   up:     f32,
}

impl Theme<'_> {
   fn first(&self, names: &str) -> Option<Color> {
      names
         .split(' ')
         .find_map(|name| Color::from_css(self.values.get(name)?))
   }

   fn chat_box(&self) -> Option<Color> {
      self.first("--channeltextarea-background")
   }

   fn surfaces(&self) -> Vec<Paint> {
      let lowest = self.first("--bg-tertiary --background-tertiary --bg-base-tertiary --bg-1");
      let lower = self.first("--bg-secondary --background-secondary --bg-base-secondary --bg-2");
      let main = self.first("--bg-primary --background-primary --bg-base-primary --bg-3");
      let raised =
         self.first("--bg-elevated --background-floating --background-modifier-hover --bg-4");
      let Some(main) = main.or(lower).or(lowest).or(raised) else {
         return self
            .chat_box()
            .map(|color| (color, CHAT_BOX))
            .into_iter()
            .collect();
      };
      let lower = lower.unwrap_or_else(|| main.move_lightness(-0.03));
      let lowest = lowest.unwrap_or_else(|| lower.move_lightness(-0.03));
      let raised = raised.unwrap_or_else(|| main.move_lightness(0.05 * self.up));
      let higher = raised.move_lightness(0.04 * self.up);
      let hovered = main.move_lightness(0.04 * self.up);
      let pressed = main.move_lightness(0.07 * self.up);
      vec![
         (lowest, &[
            "background-base-lowest",
            "background-tertiary",
            "bg-base-tertiary",
            "card-secondary-bg",
         ]),
         (lowest.mix(lower, 0.5), &[
            "background-secondary-alt",
            "input-background-default",
         ]),
         (lower, &[
            "background-base-lower",
            "background-secondary",
            "bg-base-secondary",
         ]),
         (lower, &[
            "card-background-default",
            "card-primary-bg",
            "modal-footer-background",
         ]),
         (main, &[
            "background-base-low",
            "background-primary",
            "bg-base-primary",
         ]),
         (main, &[
            "chat-background-default",
            "home-background",
            "modal-background",
         ]),
         (raised, &[
            "background-surface-high",
            "background-floating",
            "bg-surface-overlay",
            "bg-surface-raised",
         ]),
         (higher, &["background-surface-higher"]),
         (higher.move_lightness(0.03 * self.up), &[
            "background-surface-highest",
         ]),
         (main.mix(raised, 0.55).with_alpha(128), &[
            "background-mod-subtle",
         ]),
         (hovered.with_alpha(128), &["background-modifier-hover"]),
         (hovered.with_alpha(170), &["background-mod-normal"]),
         (pressed.with_alpha(165), &["background-modifier-active"]),
         (pressed.with_alpha(180), &["background-modifier-selected"]),
         (pressed.with_alpha(200), &["background-mod-strong"]),
         (
            self.chat_box().unwrap_or_else(|| main.mix(raised, 0.65)),
            CHAT_BOX,
         ),
      ]
   }

   fn accents(&self) -> Vec<Paint> {
      let Some(accent) =
         self.first("--accent-color --accent --brand-experiment --brand-500 --accent-1 --accent-2")
      else {
         return Vec::new();
      };
      let away = if accent.into_hsla().l > 0.55 {
         -1.0
      } else {
         1.0
      };
      vec![
         (accent, &[
            "background-brand",
            "brand-500",
            "focus-primary",
            "icon-brand",
            "text-brand",
         ]),
         (accent, &["mention-foreground", "text-link"]),
         (accent, &[
            "button-filled-brand-background",
            "control-primary-background-default",
         ]),
         (accent.with_alpha(52), &["mention-background"]),
         (accent.text_that_reads_on(), &[
            "button-filled-brand-text",
            "control-primary-text-default",
         ]),
         (accent.move_lightness(0.06 * away), &[
            "brand-560",
            "button-filled-brand-background-hover",
            "control-primary-background-hover",
         ]),
         (accent.move_lightness(0.11 * away), &[
            "brand-600",
            "button-filled-brand-background-active",
            "control-primary-background-active",
         ]),
      ]
   }

   fn texts(&self) -> Vec<Paint> {
      let mut paints: Vec<Paint> = Vec::new();
      if let Some(text) = self.first("--text-normal --text-primary --text-1 --text-2") {
         let strong = text.move_lightness(0.06 * self.up);
         paints.extend::<[Paint; 2]>([
            (text, &[
               "icon-default",
               "interactive-text-default",
               "text-default",
               "text-normal",
            ]),
            (strong, &[
               "header-primary",
               "icon-strong",
               "interactive-text-active",
               "text-strong",
            ]),
         ]);
         if self.up < 0.0 || text.into_hsla().l < 0.5 {
            paints.extend::<[Paint; 4]>([
               (text, &[
                  "badge-common-text",
                  "badge-secondary-text",
                  "button-outline-primary-text",
               ]),
               (text, &[
                  "control-secondary-icon-default",
                  "control-secondary-text-default",
               ]),
               (strong, &[
                  "control-icon-only-icon-active",
                  "control-icon-only-icon-hover",
                  "control-secondary-icon-active",
                  "control-secondary-icon-hover",
                  "control-secondary-text-active",
                  "control-secondary-text-hover",
               ]),
               (strong, &[
                  "interactive-icon-active",
                  "interactive-icon-hover",
                  "interactive-text-hover",
                  "redesign-channel-name-text",
                  "tab-label-text-focused",
               ]),
            ]);
         }
      }
      if let Some(quiet) = self.first("--text-muted --text-secondary --text-3 --text-4") {
         paints.extend::<[Paint; 3]>([
            (quiet, &[
               "channels-default",
               "header-secondary",
               "icon-muted",
               "text-muted",
            ]),
            (quiet, &[
               "input-placeholder-text-default",
               "interactive-text-muted",
            ]),
            (quiet.move_lightness(-0.05 * self.up), &[
               "icon-subtle",
               "text-subtle",
            ]),
         ]);
      }
      paints
   }

   fn borders(&self) -> Vec<Paint> {
      let Some(line) = self.first("--ui-border-color --background-modifier-accent --border-subtle")
      else {
         return Vec::new();
      };
      vec![
         (line, &[
            "app-border-frame",
            "background-modifier-accent",
            "input-border-default",
         ]),
         (line, &["border-normal", "border-subtle"]),
         (line.with_alpha(line.a / 2), &["border-faint"]),
         (line.move_lightness(0.08 * self.up), &["border-strong"]),
      ]
   }
}

pub fn tokens(values: &Values, mode: LightOrDark) -> BTreeMap<String, Color> {
   let theme = Theme {
      values,
      up: if mode == LightOrDark::Dark { 1.0 } else { -1.0 },
   };
   let derived = [
      theme.surfaces(),
      theme.accents(),
      theme.texts(),
      theme.borders(),
   ]
   .into_iter()
   .flatten();
   let mut tokens: BTreeMap<String, Color> = derived
      .flat_map(|(color, names)| names.iter().map(move |name| ((*name).to_owned(), color)))
      .collect();
   tokens.extend(values.iter().filter_map(|(name, value)| {
      let internal = name == RADIUS_SCALE || SHORTHANDS.split(' ').any(|short| short == name);
      let token = name.strip_prefix("--").filter(|_| !internal)?;
      Some((token.to_owned(), Color::from_css(value)?))
   }));
   tokens
}

#[cfg(test)]
mod tests {
   use super::*;

   fn painted(values: &[(&str, &str)], mode: LightOrDark) -> BTreeMap<String, Color> {
      tokens(
         &values
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect(),
         mode,
      )
   }

   #[test]
   fn one_background_gives_a_whole_set_of_layers() {
      let light = |tokens: &BTreeMap<String, Color>, name: &str| {
         tokens[&format!("background-{name}")].into_hsla().l
      };
      let layers = |tokens| {
         [
            "base-lowest",
            "base-lower",
            "base-low",
            "surface-high",
            "surface-higher",
            "surface-highest",
         ]
         .map(|name| light(&tokens, name))
      };
      let dark = layers(painted(&[("--bg-primary", "#8090a0")], LightOrDark::Dark));
      assert!(dark.is_sorted_by(|a, b| a < b), "{dark:?}");
      let [lowest, lower, low, high, higher, highest] =
         layers(painted(&[("--bg-3", "#8090a0")], LightOrDark::Light));
      assert!(lowest < lower && lower < low && highest < higher && higher < high && high < low);
      for name in ["--background-secondary", "--bg-1", "--background-floating"] {
         assert_eq!(
            painted(&[(name, "#8090a0")], LightOrDark::Dark)["background-base-low"],
            Color::rgb(0x80, 0x90, 0xA0)
         );
      }
      assert_eq!(
         painted(
            &[("--channeltextarea-background", "red")],
            LightOrDark::Dark
         )
         .len(),
         2
      );
   }

   #[test]
   fn an_accent_moves_away_from_its_own_side() {
      for (accent, brighter) in [("#202080", true), ("#c0c0ff", false)] {
         let tokens = painted(&[("--accent", accent)], LightOrDark::Dark);
         let light = |name: &str| tokens[name].into_hsla().l;
         assert_eq!(light("brand-560") > light("brand-500"), brighter);
         assert_eq!(light("brand-600") > light("brand-560"), brighter);
         assert_eq!(
            tokens["button-filled-brand-text"],
            if brighter { Color::WHITE } else { Color::INK }
         );
      }
   }

   #[test]
   fn dark_text_also_colors_the_buttons() {
      let has_buttons = |text: &str, mode| {
         painted(&[("--text-normal", text)], mode).contains_key("badge-common-text")
      };
      assert!(!has_buttons("#eeeeee", LightOrDark::Dark));
      assert!(has_buttons("#222222", LightOrDark::Dark));
      assert!(has_buttons("#eeeeee", LightOrDark::Light));
   }

   #[test]
   fn a_named_token_beats_a_derived_one() {
      let values = [
         ("--bg-primary", "#101010"),
         ("--background-base-low", "#123456"),
         ("--ui-border-color", "#ffffff80"),
         ("--text-muted", "nothing"),
         ("--text-3", "#777777"),
         ("--radius-scale", "1.5"),
         ("--own-token", "gold"),
      ];
      let tokens = painted(&values, LightOrDark::Dark);
      assert_eq!(tokens["background-base-low"], Color::rgb(0x12, 0x34, 0x56));
      assert_eq!(tokens["background-primary"], Color::rgb(0x10, 0x10, 0x10));
      assert_eq!(tokens["border-faint"], Color::rgba(255, 255, 255, 64));
      assert_eq!(tokens["text-muted"], Color::rgb(0x77, 0x77, 0x77));
      assert_eq!(tokens["own-token"], Color::rgb(255, 0xD7, 0));
      for name in ["bg-primary", "ui-border-color", "text-3", "radius-scale"] {
         assert!(!tokens.contains_key(name), "{name}");
      }
   }
}
