use std::sync::Mutex;

use base64::{
   Engine as _,
   engine::general_purpose::STANDARD,
};

use crate::{
   proto::{
      Value,
      each,
      text,
   },
   shared::held,
};

pub const LOGIN: &str = "READY";
pub const CHANGE: &str = "USER_SETTINGS_PROTO_UPDATE";

const OWN_SETTINGS: u64 = 1;
const APPEARANCE: u64 = 13;
const GROUND: u64 = 1;
const NITRO: u64 = 3;
const READY_MADE: u64 = 2;
const HOME_MADE: u64 = 4;
const MOST_COLORS: usize = 16;
const MOST_ACCOUNTS: usize = 16;

static KNOWN: Mutex<Vec<Known>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ground {
   #[default]
   Ash,
   Light,
   Dark,
   Onyx,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Theme {
   pub ground:     Ground,
   pub ready_made: Option<u32>,
   pub colors:     Vec<u32>,
   pub places:     Vec<f32>,
   pub angle:      u32,
   pub strength:   u32,
}

struct Known {
   account: Option<u64>,
   theme:   Theme,
}

impl Ground {
   const fn of(number: u64) -> Self {
      match number {
         2 => Self::Light,
         3 => Self::Dark,
         4 => Self::Onyx,
         _ => Self::Ash,
      }
   }
}

fn small(number: u64) -> Option<u32> {
   number.try_into().ok()
}

fn color(name: &[u8]) -> Option<u32> {
   let digits = text(name)?;
   let digits = digits.strip_prefix('#')?;
   let is_plain = digits.len() == 6 && digits.bytes().all(|digit| digit.is_ascii_hexdigit());
   is_plain.then(|| u32::from_str_radix(digits, 16).ok())?
}

fn wrapped(bytes: &[u8]) -> Option<u32> {
   let mut found = 0;
   each(bytes, |field, value| {
      if let (1, Value::Number(number)) = (field, value) {
         found = small(number)?;
      }
      Some(())
   })?;
   Some(found)
}

impl Theme {
   fn read(appearance: &[u8]) -> Option<Self> {
      let mut theme = Self::default();
      each(appearance, |field, value| {
         match (field, value) {
            (GROUND, Value::Number(number)) => theme.ground = Ground::of(number),
            (NITRO, Value::Bytes(nitro)) => {
               each(nitro, |field, value| {
                  match (field, value) {
                     (READY_MADE, Value::Bytes(number)) => {
                        theme.ready_made = Some(wrapped(number)?);
                     },
                     (HOME_MADE, Value::Bytes(own)) => theme.read_own(own)?,
                     _ => {},
                  }
                  Some(())
               })?;
            },
            _ => {},
         }
         Some(())
      })?;
      Some(theme)
   }

   fn read_own(&mut self, own: &[u8]) -> Option<()> {
      each(own, |field, value| {
         match (field, value) {
            (1, Value::Bytes(name)) if self.colors.len() < MOST_COLORS => {
               self.colors.push(color(name)?);
            },
            (2, Value::Bytes(places)) => {
               let places = places.as_chunks::<4>().0.iter().take(MOST_COLORS);
               self.places = places.map(|place| f32::from_le_bytes(*place)).collect();
            },
            (3, Value::Number(angle)) => self.angle = small(angle)?,
            (4, Value::Number(strength)) => self.strength = small(strength)?,
            _ => {},
         }
         Some(())
      })
   }
}

fn in_settings(settings: &str) -> Option<Option<Theme>> {
   in_saved(&STANDARD.decode(settings).ok()?)
}

fn in_saved(settings: &[u8]) -> Option<Option<Theme>> {
   let mut theme = None;
   each(settings, |field, value| {
      if let (APPEARANCE, Value::Bytes(appearance)) = (field, value) {
         theme = Some(Theme::read(appearance)?);
      }
      Some(())
   })?;
   Some(theme)
}

fn after_change(json: &str) -> Option<Theme> {
   #[derive(serde::Deserialize)]
   struct Settings {
      r#type: u64,
      proto:  String,
   }

   #[derive(serde::Deserialize)]
   struct Change {
      settings: Settings,
      #[serde(default)]
      partial:  bool,
   }

   let change: Change = serde_json::from_str(json).ok()?;
   if change.settings.r#type != OWN_SETTINGS {
      return None;
   }
   let Some(theme) = in_settings(&change.settings.proto) else {
      log::warn!("theme: Discord's new settings can't be read, the theme stays as it was");
      return None;
   };
   theme.or_else(|| (!change.partial).then(Theme::default))
}

fn remember(known: &mut Vec<Known>, account: Option<u64>, theme: Theme) -> bool {
   if let Some(known) = known.iter_mut().find(|known| known.account == account) {
      let is_new = known.theme != theme;
      known.theme = theme;
      return is_new;
   }
   if known.len() >= MOST_ACCOUNTS {
      known.remove(0);
   }
   known.push(Known { account, theme });
   true
}

fn of(known: &[Known], account: Option<u64>) -> Option<Theme> {
   let theme = |account| known.iter().find(|known| known.account == account);
   let known = theme(account).or_else(|| theme(None))?;
   Some(known.theme.clone())
}

fn keep(account: Option<u64>, theme: Theme) {
   let me = crate::account::person_signed_in();
   let is_new = remember(&mut held(&KNOWN), account, theme);
   let is_mine = account.is_none() || me.is_none() || account == me;
   if is_new && is_mine {
      tell();
   }
}

fn saved_by_discord(account: u64) -> Option<Theme> {
   let files = crate::state()?.folder_for_files();
   let settings = match crate::store::own_settings(&files, account) {
      Ok(settings) => settings?,
      Err(err) => {
         log::warn!("theme: {err}, the theme stays unknown until it changes");
         return None;
      },
   };
   let theme = in_saved(&settings);
   if theme.is_none() {
      log::warn!("theme: Discord's saved settings can't be read, the theme stays unknown");
   }
   theme.map(Option::unwrap_or_default)
}

pub fn at_login(account: Option<u64>, settings: &str) {
   if settings.is_empty() {
      return;
   }
   match in_settings(settings) {
      Some(theme) => keep(account, theme.unwrap_or_default()),
      None => log::warn!("theme: Discord's settings can't be read, the theme stays unknown"),
   }
}

pub fn changed(account: Option<u64>, json: &str) {
   if let Some(theme) = after_change(json) {
      keep(account, theme);
   }
}

pub fn tell() {
   if let Some(theme) = now()
      && let Some(host) = crate::wasm::host()
   {
      host.theme_changed(&theme);
   }
}

#[must_use]
pub fn now() -> Option<Theme> {
   let me = crate::account::person_signed_in();
   let known = of(&held(&KNOWN), me);
   if known.is_some() {
      return known;
   }
   let saved = saved_by_discord(me?)?;
   let mut known = held(&KNOWN);
   Some(of(&known, me).unwrap_or_else(|| {
      remember(&mut known, me, saved.clone());
      saved
   }))
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   const HOME_MADE_THEME: &[u8] = &[
      8, 1, 26, 32, 34, 30, 10, 7, 35, 69, 53, 53, 65, 69, 55, 10, 7, 35, 70, 70, 55, 65, 48, 48,
      18, 8, 0, 0, 0, 0, 0, 0, 128, 63, 24, 90, 32, 65,
   ];

   fn settings(appearance: &[u8]) -> String {
      let length = u8::try_from(appearance.len()).unwrap();
      STANDARD.encode([&[90, 2, 1, 2, 106, length], appearance].concat())
   }

   fn change(settings: &str, kind: u64, partial: bool) -> Option<Theme> {
      let json = json!({ "settings": { "type": kind, "proto": settings }, "partial": partial });
      after_change(&json.to_string())
   }

   #[test]
   fn own_colors_are_read_from_the_settings() {
      let mut own = HOME_MADE_THEME.to_vec();
      own[3] = u8::try_from(own.len() - 4).unwrap();
      own[5] = own[3] - 2;
      let theme = in_settings(&settings(&own)).unwrap().unwrap();
      assert_eq!(theme, Theme {
         ground:     Ground::Ash,
         ready_made: None,
         colors:     vec![0xE5_5AE7, 0xFF_7A00],
         places:     vec![0.0, 1.0],
         angle:      90,
         strength:   65,
      });
      for end in 0..own.len() {
         let cut = in_settings(&settings(&own[..end])).flatten();
         assert_ne!(cut.as_ref(), Some(&theme), "{end}");
      }
   }

   #[test]
   fn a_ready_made_theme_and_the_plain_ones_are_told_apart() {
      let read = |appearance: &[u8]| in_settings(&settings(appearance)).unwrap().unwrap();
      let ninth = read(&[8, 3, 26, 4, 18, 2, 8, 9]);
      assert_eq!((ninth.ground, ninth.ready_made), (Ground::Dark, Some(9)));
      let first = read(&[8, 2, 26, 2, 18, 0]);
      assert_eq!((first.ground, first.ready_made), (Ground::Light, Some(0)));
      let plain = read(&[8, 4]);
      assert_eq!((plain.ground, plain.ready_made), (Ground::Onyx, None));
      assert!(plain.colors.is_empty());
   }

   #[test]
   fn only_a_change_of_the_look_counts() {
      let dark = settings(&[8, 3]);
      let other = STANDARD.encode([90, 2, 1, 2]);
      assert_eq!(change(&dark, 1, true).unwrap().ground, Ground::Dark);
      assert_eq!(change(&dark, 2, true), None);
      assert_eq!(change(&other, 1, true), None);
      assert_eq!(change(&other, 1, false), Some(Theme::default()));
      assert_eq!(change("***", 1, false), None);
      assert_eq!(after_change("{}"), None);
   }

   #[test]
   fn every_account_has_its_own_theme() {
      let onyx = Theme {
         ground: Ground::Onyx,
         ..Theme::default()
      };
      let mut known = Vec::new();
      assert_eq!(of(&known, Some(1)), None);
      assert!(remember(&mut known, Some(1), onyx.clone()));
      assert!(!remember(&mut known, Some(1), onyx.clone()));
      assert!(remember(&mut known, Some(2), Theme::default()));
      assert_eq!(of(&known, Some(1)), Some(onyx));
      assert_eq!(of(&known, Some(2)), Some(Theme::default()));
      assert_eq!(of(&known, Some(3)), None);
      for account in 0..40 {
         remember(&mut known, Some(account), Theme::default());
      }
      assert_eq!(known.len(), MOST_ACCOUNTS);
   }
}
