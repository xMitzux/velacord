use crate::on_light::OnLight;

struct Palette {
   name:     &'static str,
   light:    bool,
   servers:  &'static str,
   channels: &'static str,
   chat:     &'static str,
   raised:   &'static str,
   accent:   &'static str,
   text:     &'static str,
   muted:    &'static str,
   border:   &'static str,
}

const PALETTES: [Palette; 3] = [
   Palette {
      name:     "Midnight",
      light:    false,
      servers:  "#060913",
      channels: "#0a101f",
      chat:     "#0e162a",
      raised:   "#16213c",
      accent:   "#3f6ae6",
      text:     "#dbe4f5",
      muted:    "#8d9bb8",
      border:   "#22304f",
   },
   Palette {
      name:     "Catppuccin Mocha",
      light:    false,
      servers:  "#11111b",
      channels: "#181825",
      chat:     "#1e1e2e",
      raised:   "#313244",
      accent:   "#cba6f7",
      text:     "#cdd6f4",
      muted:    "#a6adc8",
      border:   "#45475a",
   },
   Palette {
      name:     "Catppuccin Latte",
      light:    true,
      servers:  "#dce0e8",
      channels: "#e6e9ef",
      chat:     "#eff1f5",
      raised:   "#ccd0da",
      accent:   "#8839ef",
      text:     "#4c4f69",
      muted:    "#6c6f85",
      border:   "#bcc0cc",
   },
];

impl Palette {
   const fn on_light(&self) -> OnLight<'static> {
      OnLight {
         text:   self.text,
         quiet:  self.muted,
         page:   self.channels,
         raised: self.raised,
      }
   }

   fn css(&self) -> String {
      let mode = if self.light {
         "/* @mode light */\n"
      } else {
         ""
      };
      let colors = [
         ("bg-tertiary", self.servers),
         ("bg-secondary", self.channels),
         ("bg-primary", self.chat),
         ("bg-elevated", self.raised),
         ("accent-color", self.accent),
         ("text-normal", self.text),
         ("text-muted", self.muted),
         ("ui-border-color", self.border),
      ]
      .map(|(name, color)| format!("   --{name}: {color};\n"))
      .concat();
      let rest = if self.light {
         self.on_light().css()
      } else {
         String::new()
      };
      format!("{mode}:root {{\n{colors}{rest}}}\n")
   }
}

pub fn names() -> impl Iterator<Item = &'static str> {
   PALETTES.iter().map(|palette| palette.name)
}

pub fn css(name: &str) -> Option<String> {
   PALETTES
      .iter()
      .find(|palette| palette.name == name)
      .map(Palette::css)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_a_light_theme_changes_the_rest_of_the_text() {
      for palette in &PALETTES {
         let css = palette.css();
         for name in ["text-code", "reaction-text-default", "embed-background"] {
            assert_eq!(
               css.contains(&format!(" --{name}: ")),
               palette.light,
               "{name} in {}",
               palette.name
            );
         }
      }
   }
}
