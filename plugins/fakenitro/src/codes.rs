const SHIFT: u32 = 0xE_0000;
const BLACK_FLAG: char = '\u{1F3F4}';
const FLAG_END: char = '\u{E007F}';
const GAP: char = '\n';
const MOST_COLORS: usize = 5;
const FONTS: [u32; 14] = [1, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15, 16];
const EFFECTS: std::ops::RangeInclusive<u32> = 1..=7;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LooksOfName {
   pub font:   u32,
   pub effect: u32,
   pub colors: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nameplate {
   pub sku:     u64,
   pub palette: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look {
   pub colors:        Option<(u32, u32)>,
   pub effect:        Option<u64>,
   pub frame:         Option<u64>,
   pub decoration:    Option<u64>,
   pub nameplate:     Option<Nameplate>,
   pub looks_of_name: Option<LooksOfName>,
   pub banner:        Option<String>,
   pub avatar:        Option<String>,
}

enum Code {
   Colors(u32, u32),
   Effect(u64),
   Frame(u64),
   Decoration(u64),
   Nameplate(Nameplate),
   LooksOfName(LooksOfName),
   Banner(String),
   Avatar(String),
}

const fn is_hidden(character: char) -> bool {
   matches!(character, '\u{E0001}'..='\u{E007E}')
}

fn hide(text: &str) -> String {
   text
      .chars()
      .filter_map(|character| char::from_u32(u32::from(character) + SHIFT))
      .collect()
}

fn split(text: &str) -> (String, String) {
   let mut visible = String::with_capacity(text.len());
   let mut hidden = String::new();
   let mut in_flag = false;
   for character in text.chars() {
      if in_flag && (is_hidden(character) || character == FLAG_END) {
         visible.push(character);
         in_flag = character != FLAG_END;
         continue;
      }
      in_flag = character == BLACK_FLAG;
      if is_hidden(character) {
         hidden.extend(char::from_u32(u32::from(character) - SHIFT));
      } else {
         visible.push(character);
         if !hidden.is_empty() && !hidden.ends_with(GAP) {
            hidden.push(GAP);
         }
      }
   }
   (visible, hidden)
}

pub fn visible(text: &str) -> String {
   split(text).0.trim_end().to_owned()
}

fn number(text: &str) -> Option<(u64, &str)> {
   let end = text
      .find(|character: char| !character.is_ascii_digit())
      .unwrap_or(text.len());
   let (digits, rest) = text.split_at(end);
   Some((digits.parse().ok()?, rest))
}

fn sku(text: &str) -> Option<(u64, &str)> {
   let (id, rest) = number(text)?;
   (id > 1 << 40).then_some((id, rest))
}

fn hex_color(text: &str) -> Option<(u32, &str)> {
   let text = text.strip_prefix('#')?;
   let end = text
      .find(|character: char| !character.is_ascii_hexdigit())
      .unwrap_or(text.len());
   let (digits, rest) = text.split_at(end);
   if digits.is_empty() || digits.len() > 6 {
      return None;
   }
   Some((u32::from_str_radix(digits, 16).ok()?, rest))
}

fn braces(text: &str) -> Option<(&str, &str)> {
   text.strip_prefix('{')?.split_once('}')
}

fn picture(text: &str) -> Option<(String, &str)> {
   let (id, rest) = braces(text)?;
   is_picture(id).then(|| (id.to_owned(), rest))
}

pub fn is_picture(id: &str) -> bool {
   (5..=10).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn colors(text: &str) -> Option<(Code, &str)> {
   let (primary, rest) = hex_color(text)?;
   let (accent, rest) = hex_color(rest.strip_prefix(',')?)?;
   Some((Code::Colors(primary, accent), rest.strip_prefix(']')?))
}

fn nameplate(text: &str) -> Option<(Code, &str)> {
   let (inner, rest) = braces(text)?;
   let (id, palette) = inner.split_once(',')?;
   let (sku, "") = sku(id)? else {
      return None;
   };
   let known = (1..=24).contains(&palette.len())
      && palette
         .bytes()
         .all(|byte| byte.is_ascii_lowercase() || byte == b'_');
   known.then(|| {
      let palette = palette.to_owned();
      (Code::Nameplate(Nameplate { sku, palette }), rest)
   })
}

fn looks_of_name(text: &str) -> Option<(Code, &str)> {
   let (inner, rest) = braces(text)?;
   let numbers = inner
      .split(',')
      .map(|part| part.parse::<u32>().ok())
      .collect::<Option<Vec<_>>>()?;
   let [font, effect, colors @ ..] = numbers.as_slice() else {
      return None;
   };
   let fits = FONTS.contains(font)
      && EFFECTS.contains(effect)
      && (1..=MOST_COLORS).contains(&colors.len())
      && colors.iter().all(|&color| color <= 0xFF_FFFF);
   fits.then(|| {
      let style = LooksOfName {
         font:   *font,
         effect: *effect,
         colors: colors.to_vec(),
      };
      (Code::LooksOfName(style), rest)
   })
}

fn code_at(text: &str) -> Option<(Code, &str)> {
   if let Some(rest) = text.strip_prefix('[') {
      return colors(rest);
   }
   if let Some(rest) = text.strip_prefix("/a") {
      return sku(rest).map(|(id, rest)| (Code::Decoration(id), rest));
   }
   if let Some(rest) = text.strip_prefix("fx") {
      return sku(rest).map(|(id, rest)| (Code::Effect(id), rest));
   }
   if let Some(rest) = text.strip_prefix("pf") {
      return sku(rest).map(|(id, rest)| (Code::Frame(id), rest));
   }
   if let Some(rest) = text.strip_prefix('n') {
      return nameplate(rest);
   }
   if let Some(rest) = text.strip_prefix('S') {
      return looks_of_name(rest);
   }
   if let Some(rest) = text.strip_prefix('B') {
      return picture(rest).map(|(id, rest)| (Code::Banner(id), rest));
   }
   let rest = text.strip_prefix('P')?;
   picture(rest).map(|(id, rest)| (Code::Avatar(id), rest))
}

impl Look {
   pub fn read(texts: &[&str]) -> Self {
      let mut look = Self::default();
      for text in texts {
         let (_, hidden) = split(text);
         let mut left = hidden.as_str();
         while !left.is_empty() {
            if let Some((code, rest)) = code_at(left) {
               look.keep_first(code);
               left = rest;
            } else {
               let mut characters = left.chars();
               characters.next();
               left = characters.as_str();
            }
         }
      }
      look
   }

   fn keep_first(&mut self, code: Code) {
      match code {
         Code::Colors(primary, accent) => {
            self.colors.get_or_insert((primary, accent));
         },
         Code::Effect(id) => {
            self.effect.get_or_insert(id);
         },
         Code::Frame(id) => {
            self.frame.get_or_insert(id);
         },
         Code::Decoration(id) => {
            self.decoration.get_or_insert(id);
         },
         Code::Nameplate(plate) => {
            self.nameplate.get_or_insert(plate);
         },
         Code::LooksOfName(style) => {
            self.looks_of_name.get_or_insert(style);
         },
         Code::Banner(id) => {
            self.banner.get_or_insert(id);
         },
         Code::Avatar(id) => {
            self.avatar.get_or_insert(id);
         },
      }
   }

   pub fn is_empty(&self) -> bool {
      *self == Self::default()
   }

   pub fn write(&self) -> String {
      let mut plain = String::new();
      if let Some((primary, accent)) = self.colors {
         plain.push_str(&format!("[#{primary:06x},#{accent:06x}]"));
      }
      if let Some(id) = self.effect {
         plain.push_str(&format!("fx{id}"));
      }
      if let Some(id) = self.frame {
         plain.push_str(&format!("pf{id}"));
      }
      if let Some(id) = self.decoration {
         plain.push_str(&format!("/a{id}"));
      }
      if let Some(Nameplate { sku, palette }) = &self.nameplate {
         plain.push_str(&format!("n{{{sku},{palette}}}"));
      }
      if let Some(style) = &self.looks_of_name {
         let colors = style
            .colors
            .iter()
            .map(|color| format!(",{color}"))
            .collect::<String>();
         plain.push_str(&format!("S{{{},{}{colors}}}", style.font, style.effect));
      }
      if let Some(id) = &self.banner {
         plain.push_str(&format!("B{{{id}}}"));
      }
      if let Some(id) = &self.avatar {
         plain.push_str(&format!("P{{{id}}}"));
      }
      hide(&plain)
   }
}

#[cfg(test)]
mod tests {
   use super::{
      Look,
      LooksOfName,
      Nameplate,
      hide,
      visible,
   };

   fn full() -> Look {
      Look {
         colors:        Some((0x58_65F2, 0xEB_459E)),
         effect:        Some(1_158_572_178_179_108_968),
         frame:         Some(1_515_124_557_290_410_204),
         decoration:    Some(1_287_835_633_485_877_369),
         nameplate:     Some(Nameplate {
            sku:     1_519_009_618_574_053_668,
            palette: "bubble_gum".to_owned(),
         }),
         looks_of_name: Some(LooksOfName {
            font:   11,
            effect: 2,
            colors: vec![2_797_222, 16_762_000],
         }),
         banner:        Some("bYGGXnq".to_owned()),
         avatar:        Some("aB3dE".to_owned()),
      }
   }

   #[test]
   fn everything_written_can_be_read_again() {
      let bio = format!("Hello there{}", full().write());
      assert_eq!(Look::read(&[&bio]), full());
      assert_eq!(visible(&bio), "Hello there");
   }

   #[test]
   fn the_codes_match_the_known_characters() {
      let colors = Look {
         colors: Some((0x58_65F2, 0xEB_459E)),
         ..Look::default()
      };
      let expected = "\u{E005B}\u{E0023}\u{E0035}\u{E0038}\u{E0036}\u{E0035}\u{E0066}\u{E0032}\u{E002C}\u{E0023}\u{E0065}\u{E0062}\u{E0034}\u{E0035}\u{E0039}\u{E0065}\u{E005D}";
      assert_eq!(colors.write(), expected);
   }

   #[test]
   fn visible_text_never_counts_as_a_code() {
      let bio = format!(
         "fx1111111111111111111 [#ff0000,#00ff00] {}",
         hide("fx1158572178179108968")
      );
      let look = Look::read(&[&bio]);
      assert_eq!(look.effect, Some(1_158_572_178_179_108_968));
      assert_eq!(look.colors, None);
   }

   #[test]
   fn visible_text_between_two_halves_breaks_the_code() {
      let bio = format!("{}x{}", hide("fx11585721"), hide("78179108968"));
      assert!(Look::read(&[&bio]).is_empty());
   }

   #[test]
   fn a_region_flag_stays_and_is_not_a_code() {
      let flag = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
      let bio = format!("{flag} hi{}", hide("P{bYGGXnq}"));
      assert_eq!(visible(&bio), format!("{flag} hi"));
      assert_eq!(Look::read(&[&bio]).avatar.as_deref(), Some("bYGGXnq"));
      assert!(Look::read(&[flag]).is_empty());
   }

   #[test]
   fn the_first_text_wins() {
      let first = hide("[#111111,#222222]");
      let second = hide("[#333333,#444444]fx1158572178179108968");
      let look = Look::read(&[&first, &second]);
      assert_eq!(look.colors, Some((0x11_1111, 0x22_2222)));
      assert_eq!(look.effect, Some(1_158_572_178_179_108_968));
   }

   #[test]
   fn made_up_values_are_ignored() {
      for code in [
         "B{../../evil}",
         "P{ab}",
         "n{1519009618574053668,../x}",
         "n{12,violet}",
         "S{99,2,1}",
         "S{11,9,1}",
         "S{11,2,99999999}",
         "S{11,2}",
         "S{11,2,1,2,3,4,5,6}",
         "[#1234567,#000000]",
         "fx12",
         "fx99999999999999999999999",
         "/a",
         "n{",
      ] {
         assert!(Look::read(&[&hide(code)]).is_empty(), "{code}");
      }
   }

   #[test]
   fn an_empty_look_writes_nothing() {
      assert!(Look::default().write().is_empty());
      assert!(Look::read(&["just a bio", ""]).is_empty());
   }
}
