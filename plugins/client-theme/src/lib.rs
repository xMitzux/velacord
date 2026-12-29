use std::cell::RefCell;

use velacord_sdk::{
   app,
   looks::{
      self,
      Look,
      LookTrouble,
   },
   screen,
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Strength {
   #[offer(value = "subtle", label = "Subtle")]
   Subtle,
   #[offer(value = "medium", label = "Medium")]
   Medium,
   #[offer(value = "strong", label = "Strong")]
   Strong,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "color",
      title = "Theme color",
      about = "A color code like #5865f2. Discord's backgrounds and buttons take on this color",
      usual = "#5865f2"
   )]
   color:    String,
   #[option(
      key = "strength",
      title = "Tint strength",
      about = "How strongly the backgrounds are tinted",
      usual = Strength::Medium
   )]
   strength: Strength,
}

thread_local! {
   static LOOK: RefCell<Option<Look>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy)]
struct Hsl {
   hue:        f32,
   saturation: f32,
   lightness:  f32,
}

fn parse_hex(text: &str) -> Option<(u8, u8, u8)> {
   let digits = text.trim().trim_start_matches('#');
   let expanded: String = match digits.len() {
      3 => digits.chars().flat_map(|digit| [digit, digit]).collect(),
      6 => digits.to_owned(),
      _ => return None,
   };
   let channel = |at: usize| u8::from_str_radix(expanded.get(at..at + 2)?, 16).ok();
   Some((channel(0)?, channel(2)?, channel(4)?))
}

fn to_hsl((red, green, blue): (u8, u8, u8)) -> Hsl {
   let [red, green, blue] = [red, green, blue].map(|channel| f32::from(channel) / 255.0);
   let high = red.max(green).max(blue);
   let low = red.min(green).min(blue);
   let lightness = (high + low) / 2.0;
   let spread = high - low;
   if spread <= f32::EPSILON {
      return Hsl {
         hue: 0.0,
         saturation: 0.0,
         lightness,
      };
   }
   let saturation = spread / (1.0 - (2.0 * lightness - 1.0).abs());
   let hue = if (high - red).abs() <= f32::EPSILON {
      60.0 * ((green - blue) / spread).rem_euclid(6.0)
   } else if (high - green).abs() <= f32::EPSILON {
      60.0 * ((blue - red) / spread + 2.0)
   } else {
      60.0 * ((red - green) / spread + 4.0)
   };
   Hsl {
      hue,
      saturation,
      lightness,
   }
}

fn hex(color: Hsl) -> String {
   let saturation = color.saturation.clamp(0.0, 1.0);
   let lightness = color.lightness.clamp(0.0, 1.0);
   let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
   let sector = color.hue.rem_euclid(360.0) / 60.0;
   let middle = chroma * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
   let (red, green, blue) = match sector {
      at if at < 1.0 => (chroma, middle, 0.0),
      at if at < 2.0 => (middle, chroma, 0.0),
      at if at < 3.0 => (0.0, chroma, middle),
      at if at < 4.0 => (0.0, middle, chroma),
      at if at < 5.0 => (middle, 0.0, chroma),
      _ => (chroma, 0.0, middle),
   };
   let offset = lightness - chroma / 2.0;
   let byte = |channel: f32| ((channel + offset) * 255.0).round().clamp(0.0, 255.0) as u8;
   format!("#{:02x}{:02x}{:02x}", byte(red), byte(green), byte(blue))
}

fn shade(base: Hsl, saturation: f32, lightness: f32) -> String {
   hex(Hsl {
      hue: base.hue,
      saturation: base.saturation.min(saturation),
      lightness,
   })
}

fn palette(base: Hsl, strength: Strength, dark: bool) -> Vec<(&'static str, String)> {
   let tint = match strength {
      Strength::Subtle => 0.12,
      Strength::Medium => 0.25,
      Strength::Strong => 0.45,
   };
   let accent = hex(base);
   if dark {
      vec![
         ("bg-tertiary", shade(base, tint, 0.07)),
         ("bg-secondary", shade(base, tint, 0.10)),
         ("bg-primary", shade(base, tint, 0.13)),
         ("bg-elevated", shade(base, tint, 0.17)),
         ("ui-border-color", shade(base, tint, 0.22)),
         ("text-normal", shade(base, tint * 0.6, 0.92)),
         ("text-muted", shade(base, tint * 0.6, 0.66)),
         ("accent-color", accent),
      ]
   } else {
      vec![
         ("bg-tertiary", shade(base, tint, 0.86)),
         ("bg-secondary", shade(base, tint, 0.91)),
         ("bg-primary", shade(base, tint, 0.96)),
         ("bg-elevated", shade(base, tint, 0.99)),
         ("ui-border-color", shade(base, tint, 0.80)),
         ("text-normal", shade(base, tint * 0.6, 0.12)),
         ("text-muted", shade(base, tint * 0.6, 0.38)),
         ("accent-color", accent),
      ]
   }
}

fn css(base: Hsl, strength: Strength) -> String {
   let block = |selector: &str, dark: bool| {
      let body = palette(base, strength, dark)
         .into_iter()
         .map(|(name, value)| format!(" --{name}: {value};"))
         .collect::<String>();
      format!("{selector} {{{body} }}")
   };
   format!(
      "{} {}",
      block(".theme-dark", true),
      block(".theme-light", false)
   )
}

enum Applied {
   Done,
   BadColor,
   Unsupported,
   Failed,
}

fn apply(options: &Options) -> Applied {
   let Some(rgb) = parse_hex(&options.color) else {
      return Applied::BadColor;
   };
   LOOK.set(None);
   match looks::style(&css(to_hsl(rgb), options.strength)) {
      Ok(look) => {
         LOOK.set(Some(look));
         Applied::Done
      },
      Err(LookTrouble::OtherSystem) => Applied::Unsupported,
      Err(LookTrouble::Failed(reason)) => {
         app::warn(&format!("client-theme: {reason}"));
         Applied::Failed
      },
   }
}

struct ClientTheme;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Colors Discord with any accent color you pick, without Nitro",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ClientTheme {
   async fn start() -> Result<(), String> {
      match apply(&Options::load()) {
         Applied::BadColor => {
            screen::toast("Client theme: the color is not valid. Use a code like #5865f2")
         },
         Applied::Unsupported => {
            screen::toast("Client theme does not work in this Discord version")
         },
         Applied::Failed => screen::toast("Client theme could not be applied"),
         Applied::Done => {},
      }
      Ok(())
   }

   async fn changed(_key: OptionsKey, options: Options) {
      match apply(&options) {
         Applied::Done => screen::toast("Theme color updated"),
         Applied::BadColor => screen::toast("That is not a color. Use a code like #5865f2"),
         Applied::Unsupported => {
            screen::toast("Client theme does not work in this Discord version")
         },
         Applied::Failed => screen::toast("Could not update the theme color"),
      }
   }
}
