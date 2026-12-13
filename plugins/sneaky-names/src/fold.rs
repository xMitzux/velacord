#![allow(dead_code)]

pub fn invisible(letter: char) -> bool {
   matches!(
      letter,
      '\u{00AD}'
         | '\u{034F}'
         | '\u{115F}'
         | '\u{1160}'
         | '\u{17B4}'
         | '\u{17B5}'
         | '\u{180E}'
         | '\u{200B}'
         | '\u{202A}'..='\u{202E}'
         | '\u{2060}'..='\u{2064}'
         | '\u{2066}'..='\u{206F}'
         | '\u{3164}'
         | '\u{FEFF}'
         | '\u{FFA0}'
   )
}

pub fn reverses(letter: char) -> bool {
   letter == '\u{202E}'
}

fn latin_twin(letter: char) -> Option<char> {
   Some(match letter {
      'а' | 'α' | 'ɑ' | '@' | '4' => 'a',
      'в' | 'β' | 'Ь' | 'ь' => 'b',
      'с' | 'ϲ' | '¢' => 'c',
      'ԁ' => 'd',
      'е' | 'ё' | 'ε' | '3' | 'є' => 'e',
      'ƒ' => 'f',
      'ɡ' | '9' => 'g',
      'һ' | 'н' => 'h',
      'і' | 'ι' | 'ı' | '1' | '!' | '|' | 'ӏ' => 'i',
      'ј' => 'j',
      'κ' | 'к' => 'k',
      'ⅼ' => 'l',
      'м' => 'm',
      'п' | 'η' => 'n',
      'о' | 'ο' | 'σ' | '0' | 'ө' => 'o',
      'р' | 'ρ' => 'p',
      'ԛ' => 'q',
      'г' => 'r',
      'ѕ' | '$' | '5' => 's',
      'т' | 'τ' | '7' | '+' => 't',
      'υ' | 'ս' => 'u',
      'ν' | 'ѵ' => 'v',
      'ш' | 'ω' | 'ԝ' => 'w',
      'х' | 'χ' => 'x',
      'у' | 'γ' | 'ү' => 'y',
      'ᴢ' | '2' => 'z',
      _ => return None,
   })
}

pub fn fold(name: &str) -> String {
   let mut out = String::new();
   for letter in name.chars().filter(|letter| !invisible(*letter)) {
      for lower in letter.to_lowercase() {
         if let Some(twin) = latin_twin(lower) {
            out.push(twin);
         } else if lower.is_alphanumeric() {
            out.push(lower);
         }
      }
   }
   let mut squeezed = String::new();
   for letter in out.replace("rn", "m").replace("vv", "w").chars() {
      if letter == 'l' {
         squeezed.push('i');
      } else {
         squeezed.push(letter);
      }
   }
   squeezed
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Script {
   Latin,
   Cyrillic,
   Greek,
   Other,
}

pub fn script_of(letter: char) -> Option<Script> {
   if !letter.is_alphabetic() {
      return None;
   }
   Some(match letter as u32 {
      0x41..=0x5A | 0x61..=0x7A | 0xC0..=0x24F | 0x1E00..=0x1EFF => Script::Latin,
      0x400..=0x52F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => Script::Cyrillic,
      0x370..=0x3FF | 0x1F00..=0x1FFF => Script::Greek,
      _ => Script::Other,
   })
}

pub fn mixed_word(name: &str) -> bool {
   name.split(|letter: char| !letter.is_alphabetic()).any(|word| {
      let mut latin = 0;
      let mut foreign = 0;
      for letter in word.chars() {
         match script_of(letter) {
            Some(Script::Latin) => latin += 1,
            Some(Script::Cyrillic | Script::Greek) if latin_twin(letter.to_lowercase().next().unwrap_or(letter)).is_some() => foreign += 1,
            _ => {},
         }
      }
      latin >= 2 && foreign >= 1
   })
}

pub fn distance(a: &str, b: &str) -> usize {
   let a = a.chars().collect::<Vec<_>>();
   let b = b.chars().collect::<Vec<_>>();
   let mut row = (0..=b.len()).collect::<Vec<_>>();
   for (i, left) in a.iter().enumerate() {
      let mut previous = row[0];
      row[0] = i + 1;
      for (j, right) in b.iter().enumerate() {
         let current = row[j + 1];
         row[j + 1] = if left == right {
            previous
         } else {
            1 + previous.min(row[j]).min(row[j + 1])
         };
         previous = current;
      }
   }
   row[b.len()]
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn folds_lookalikes() {
      assert_eq!(fold("Pаypаl"), fold("paypal"));
      assert_eq!(fold("M0d_Team"), fold("modteam"));
      assert!(mixed_word("Pаypal"));
      assert!(!mixed_word("Привет"));
      assert!(!mixed_word("Hello World"));
      assert_eq!(distance("kitten", "sitting"), 3);
   }
}
