use std::ops::Range;

use velacord_sdk::{
   Tree,
   app,
   coding,
   store,
};

const APPEARANCE_NUMBER: u32 = 13;
const BASE_THEME_FIELD: u32 = 1;
const CLIENT_THEME_NUMBER: u32 = 3;
const FRONTEND_SETTINGS: u64 = 1;
const SAVED_THEME: &str = "clientThemeSettings:";
const LONGEST_NUMBER: usize = 10;

pub struct Field {
   pub number: u32,
   pub start:  usize,
   pub end:    usize,
   pub data:   Option<Range<usize>>,
}

struct Reader<'proto> {
   proto: &'proto [u8],
   at:    usize,
}

impl Reader<'_> {
   fn number(&mut self) -> Result<u64, &'static str> {
      let mut value = 0;
      for place in 0..LONGEST_NUMBER {
         let byte = *self
            .proto
            .get(self.at)
            .ok_or("the settings end in the middle of a number")?;
         self.at += 1;
         value |= u64::from(byte & 0x7F) << (7 * place);
         if byte & 0x80 == 0 {
            return Ok(value);
         }
      }
      Err("a number in the settings never ends")
   }

   fn skip(&mut self, length: u64) -> Result<Range<usize>, &'static str> {
      let start = self.at;
      self.at = usize::try_from(length)
         .ok()
         .and_then(|length| start.checked_add(length))
         .filter(|end| *end <= self.proto.len())
         .ok_or("the settings are cut off")?;
      Ok(start..self.at)
   }
}

pub fn read_proto(proto: &[u8]) -> Result<Vec<Field>, &'static str> {
   let mut reader = Reader { proto, at: 0 };
   let mut fields = Vec::new();
   while reader.at < proto.len() {
      let start = reader.at;
      let tag = reader.number()?;
      let number =
         u32::try_from(tag >> 3).map_err(|_| "a field number in the settings is too big")?;
      let data = match tag & 7 {
         0 => {
            reader.number()?;
            None
         },
         1 => {
            reader.skip(8)?;
            None
         },
         2 => {
            let length = reader.number()?;
            Some(reader.skip(length)?)
         },
         5 => {
            reader.skip(4)?;
            None
         },
         _ => return Err("the settings have a field of an unknown kind"),
      };
      fields.push(Field {
         number,
         start,
         end: reader.at,
         data,
      });
   }
   Ok(fields)
}

fn push_number(out: &mut Vec<u8>, mut value: u64) {
   while value >= 0x80 {
      out.push((value & 0x7F) as u8 | 0x80);
      value >>= 7;
   }
   out.push(value as u8);
}

pub fn field_with_length(out: &mut Vec<u8>, number: u32, content: &[u8]) {
   push_number(out, u64::from(number) << 3 | 2);
   push_number(out, content.len() as u64);
   out.extend_from_slice(content);
}

fn read(settings: &str) -> Result<Vec<u8>, &'static str> {
   coding::from_base64(settings).ok_or("these settings aren't base64")
}

pub fn without_theme(settings: &str) -> Result<Option<String>, &'static str> {
   let proto = read(settings)?;
   let mut out = Vec::with_capacity(proto.len());
   let mut stripped = false;
   for field in read_proto(&proto)? {
      let appearance = field
         .data
         .clone()
         .filter(|_| field.number == APPEARANCE_NUMBER)
         .map(|range| &proto[range]);
      let Some(appearance) = appearance else {
         out.extend_from_slice(&proto[field.start..field.end]);
         continue;
      };
      let mut inner = Vec::with_capacity(appearance.len());
      for part in read_proto(appearance)? {
         if part.number == CLIENT_THEME_NUMBER {
            stripped = true;
         } else {
            inner.extend_from_slice(&appearance[part.start..part.end]);
         }
      }
      field_with_length(&mut out, APPEARANCE_NUMBER, &inner);
   }
   Ok(stripped.then(|| coding::base64(&out)))
}

#[derive(Debug, PartialEq, Eq)]
enum Choice {
   Theme(Vec<u8>),
   Plain,
   Untouched,
}

fn choice_in(settings: &str) -> Result<Choice, &'static str> {
   let proto = read(settings)?;
   let mut choice = Choice::Untouched;
   for field in read_proto(&proto)? {
      let (APPEARANCE_NUMBER, Some(range)) = (field.number, field.data) else {
         continue;
      };
      let appearance = &proto[range];
      for part in read_proto(appearance)? {
         match (part.number, part.data) {
            (CLIENT_THEME_NUMBER, Some(theme)) if !theme.is_empty() => {
               choice = Choice::Theme(appearance[theme].to_vec());
            },
            (CLIENT_THEME_NUMBER | BASE_THEME_FIELD, _) if !matches!(choice, Choice::Theme(_)) => {
               choice = Choice::Plain;
            },
            _ => {},
         }
      }
   }
   Ok(choice)
}

fn themed_appearance(appearance: &[u8], theme: &[u8]) -> Result<Option<Vec<u8>>, &'static str> {
   let mut out = Vec::with_capacity(appearance.len() + theme.len() + 4);
   let mut placed = false;
   for part in read_proto(appearance)? {
      if part.number != CLIENT_THEME_NUMBER {
         out.extend_from_slice(&appearance[part.start..part.end]);
         continue;
      }
      if part.data.is_some_and(|range| !range.is_empty()) {
         return Ok(None);
      }
      if !placed {
         field_with_length(&mut out, CLIENT_THEME_NUMBER, theme);
         placed = true;
      }
   }
   if !placed {
      field_with_length(&mut out, CLIENT_THEME_NUMBER, theme);
   }
   Ok(Some(out))
}

fn with_theme(settings: &str, theme: &[u8]) -> Result<Option<String>, &'static str> {
   let proto = read(settings)?;
   let mut out = Vec::with_capacity(proto.len() + theme.len() + 8);
   let mut placed = false;
   for field in read_proto(&proto)? {
      let appearance = field
         .data
         .clone()
         .filter(|_| field.number == APPEARANCE_NUMBER);
      let Some(range) = appearance else {
         out.extend_from_slice(&proto[field.start..field.end]);
         continue;
      };
      let Some(themed) = themed_appearance(&proto[range], theme)? else {
         return Ok(None);
      };
      if placed {
         out.extend_from_slice(&proto[field.start..field.end]);
      } else {
         field_with_length(&mut out, APPEARANCE_NUMBER, &themed);
         placed = true;
      }
   }
   if !placed {
      let appearance = themed_appearance(&[], theme)?.unwrap_or_default();
      field_with_length(&mut out, APPEARANCE_NUMBER, &appearance);
   }
   Ok(Some(coding::base64(&out)))
}

pub fn key_of_theme(user: Option<u64>) -> String {
   user.map_or_else(
      || SAVED_THEME.to_owned(),
      |user| format!("{SAVED_THEME}{user}"),
   )
}

pub fn keep_theme(settings: &str, key: &str) -> Result<(), String> {
   match choice_in(settings)? {
      Choice::Theme(theme) => {
         store::write(key, &format!("\"{}\"", coding::base64(&theme)))
            .map_err(|err| format!("saving it: {}", err.name()))
      },
      Choice::Plain => {
         store::forget(key);
         Ok(())
      },
      Choice::Untouched => Ok(()),
   }
}

fn restore(place: &Tree, key: &str, user: Option<u64>) {
   let Some(settings) = place.field(key).and_then(|settings| settings.as_text()) else {
      return;
   };
   let Some(saved) = store::read(&key_of_theme(user)) else {
      return;
   };
   let theme = coding::from_base64(saved.trim_matches('"')).filter(|theme| !theme.is_empty());
   let themed = theme
      .ok_or("the saved theme is not base64")
      .and_then(|theme| with_theme(&settings, &theme));
   match themed {
      Ok(Some(themed)) => {
         if !place.change(key, &format!("\"{themed}\"")) {
            app::warn("putting your theme back: Discord's settings could not be changed");
         }
      },
      Ok(None) => {},
      Err(err) => app::warn(&format!("putting your theme back: {err}")),
   }
}

pub fn restore_at_start(ready: &Tree, user: Option<u64>) {
   restore(ready, "user_settings_proto", user);
}

pub fn restore_received(body: &Tree, user: Option<u64>) {
   if let Some(answer) = body.at("") {
      restore(&answer, "settings", user);
   }
}

pub fn restore_pushed(update: &Tree, user: Option<u64>) {
   let Some(settings) = update.at("settings") else {
      return;
   };
   if settings.id("type") == Some(FRONTEND_SETTINGS) {
      restore(&settings, "proto", user);
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const BEFORE: [u8; 4] = [10, 2, 24, 12];
   const AFTER: [u8; 4] = [130, 1, 1, 7];
   const THEME: [u8; 4] = [10, 2, 8, 5];

   fn settings(appearance: Option<&[u8]>) -> String {
      let mut proto = BEFORE.to_vec();
      if let Some(appearance) = appearance {
         field_with_length(&mut proto, APPEARANCE_NUMBER, appearance);
      }
      proto.extend(AFTER);
      coding::base64(&proto)
   }

   #[test]
   fn a_saved_theme_goes_back_to_its_place() {
      let themed = with_theme(&settings(Some(&[8, 1, 32, 1])), &THEME);
      assert_eq!(
         themed,
         Ok(Some(settings(Some(&[8, 1, 32, 1, 26, 4, 10, 2, 8, 5]))))
      );
      let emptied = with_theme(&settings(Some(&[8, 1, 26, 0, 32, 1])), &THEME);
      assert_eq!(
         emptied,
         Ok(Some(settings(Some(&[8, 1, 26, 4, 10, 2, 8, 5, 32, 1]))))
      );
   }

   #[test]
   fn settings_without_an_appearance_get_one_at_the_end() {
      let mut expected = [BEFORE, AFTER].concat();
      expected.extend([106, 6, 26, 4, 10, 2, 8, 5]);
      assert_eq!(
         with_theme(&settings(None), &THEME),
         Ok(Some(coding::base64(&expected)))
      );
   }

   #[test]
   fn a_theme_from_discord_is_never_replaced() {
      assert_eq!(
         with_theme(&settings(Some(&[26, 2, 8, 9])), &THEME),
         Ok(None)
      );
   }

   #[test]
   fn what_was_cut_out_can_be_put_back() {
      let picked = settings(Some(&[8, 1, 26, 4, 10, 2, 8, 5]));
      let sent = without_theme(&picked).unwrap().unwrap();
      let Choice::Theme(theme) = choice_in(&picked).unwrap() else {
         panic!("the theme was not found");
      };
      assert_eq!(with_theme(&sent, &theme), Ok(Some(picked)));
   }

   #[test]
   fn picking_a_plain_theme_is_noticed() {
      assert_eq!(choice_in(&settings(Some(&[8, 1]))), Ok(Choice::Plain));
      assert_eq!(
         choice_in(&settings(Some(&[8, 1, 26, 0]))),
         Ok(Choice::Plain)
      );
      assert_eq!(choice_in(&settings(Some(&[26, 0]))), Ok(Choice::Plain));
      assert_eq!(choice_in(&settings(Some(&[32, 1]))), Ok(Choice::Untouched));
      assert_eq!(choice_in(&settings(None)), Ok(Choice::Untouched));
      assert_eq!(
         choice_in(&settings(Some(&[26, 4, 10, 2, 8, 5, 8, 1]))),
         Ok(Choice::Theme(THEME.to_vec()))
      );
   }

   #[test]
   fn broken_settings_change_nothing() {
      for broken in [
         "***".to_owned(),
         "A".to_owned(),
         coding::base64(&[0xFF; 12]),
         coding::base64(&[106, 9, 8]),
         coding::base64(&[107, 0]),
         coding::base64(&[9, 1, 2]),
         coding::base64(&[106, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 1]),
      ] {
         assert!(with_theme(&broken, &THEME).is_err(), "{broken}");
         assert!(choice_in(&broken).is_err(), "{broken}");
      }
   }

   #[test]
   fn base64_reads_like_everywhere_else() {
      assert_eq!(
         coding::base64(b"any carnal pleas"),
         "YW55IGNhcm5hbCBwbGVhcw=="
      );
      assert_eq!(coding::base64(&[10, 2, 8, 5]), "CgIIBQ==");
      assert_eq!(coding::from_base64("CgIIBQ=="), Some(vec![10, 2, 8, 5]));
      assert_eq!(coding::from_base64("CgIIBQ"), Some(vec![10, 2, 8, 5]));
      assert_eq!(coding::from_base64(""), Some(Vec::new()));
   }

   #[test]
   fn big_numbers_are_written_like_they_are_read() {
      let mut out = Vec::new();
      field_with_length(&mut out, 1000, &[7; 300]);
      let fields = read_proto(&out).unwrap();
      assert_eq!(
         (fields.len(), fields[0].number, fields[0].data.clone()),
         (1, 1000, Some(4..304))
      );
      assert_eq!(key_of_theme(None), "clientThemeSettings:");
      assert_eq!(key_of_theme(Some(5)), "clientThemeSettings:5");
   }
}
