const JOINER: char = '\u{200D}';
const KEYCAP: char = '\u{20E3}';

const SPARE_LETTERS: [(char, &[&str]); 21] = [
   ('A', &["🅰️"]),
   ('B', &["🅱️"]),
   ('C', &["©️"]),
   ('E', &["📧"]),
   ('H', &["♓"]),
   ('I', &["ℹ️"]),
   ('M', &["Ⓜ️", "♏"]),
   ('N', &["♑"]),
   ('O', &["🅾️", "⭕"]),
   ('P', &["🅿️"]),
   ('R', &["®️"]),
   ('S', &["💲"]),
   ('T', &["✝️"]),
   ('U', &["⛎"]),
   ('V', &["♈"]),
   ('X', &["❌", "✖️"]),
   ('Z', &["💤"]),
   ('!', &["❗", "❕"]),
   ('?', &["❓", "❔"]),
   ('+', &["➕"]),
   ('-', &["➖"]),
];

const fn is_flag_letter(letter: char) -> bool {
   matches!(letter, '\u{1F1E6}'..='\u{1F1FF}')
}

const fn belongs_to_previous(letter: char) -> bool {
   matches!(
      letter,
      JOINER | KEYCAP | '\u{FE0E}' | '\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}'
   )
}

fn custom_emoji(text: &str) -> Option<(String, usize)> {
   let end = text.find('>')?;
   let inside = text.get(1..end)?;
   let named = inside
      .strip_prefix("a:")
      .or_else(|| inside.strip_prefix(':'))?;
   let (name, id) = named.split_once(':')?;
   let is_valid =
      !name.is_empty() && !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit());
   is_valid.then(|| (named.to_owned(), end + 1))
}

fn standard_emoji(text: &str) -> &str {
   let mut letters = text.char_indices().peekable();
   let first = letters.next().map(|(_, letter)| letter);
   if first.is_some_and(is_flag_letter) {
      letters.next_if(|(_, letter)| is_flag_letter(*letter));
   }
   let mut joined = false;
   while let Some((_, letter)) =
      letters.next_if(|(_, letter)| joined || belongs_to_previous(*letter))
   {
      joined = letter == JOINER;
   }
   let end = letters.peek().map_or(text.len(), |(at, _)| *at);
   &text[..end]
}

pub fn split(text: &str) -> Vec<String> {
   let mut emojis: Vec<String> = Vec::new();
   let mut rest = text.trim_start();
   while !rest.is_empty() {
      let (emoji, length) = if rest.starts_with('<') {
         custom_emoji(rest).unwrap_or_else(|| (String::new(), 1))
      } else {
         let found = standard_emoji(rest);
         let is_emoji =
            !found.starts_with(|letter: char| letter.is_ascii()) || found.ends_with(KEYCAP);
         (
            if is_emoji {
               found.to_owned()
            } else {
               String::new()
            },
            found.len(),
         )
      };
      if !emoji.is_empty() && !emojis.contains(&emoji) {
         emojis.push(emoji);
      }
      rest = rest[length..].trim_start();
   }
   emojis
}

fn choices_for(letter: char) -> Vec<String> {
   let mut choices = Vec::new();
   if letter.is_ascii_uppercase() {
      let place = u32::from(letter) - u32::from('A');
      choices.extend(char::from_u32(0x1F1E6 + place).map(String::from));
   }
   if letter.is_ascii_digit() || matches!(letter, '#' | '*') {
      choices.push(format!("{letter}\u{FE0F}{KEYCAP}"));
   }
   for (spare, emojis) in SPARE_LETTERS {
      if spare == letter {
         choices.extend(emojis.iter().map(|emoji| (*emoji).to_owned()));
      }
   }
   choices
}

pub fn spell(word: &str) -> Option<Vec<String>> {
   let mut used: Vec<String> = Vec::new();
   for letter in word.chars().filter(|letter| !letter.is_whitespace()) {
      let free = choices_for(letter.to_ascii_uppercase())
         .into_iter()
         .find(|emoji| !used.contains(emoji))?;
      used.push(free);
   }
   (!used.is_empty()).then_some(used)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn these_letters_can_be_used_twice() {
      for letter in "EHMNUVZ".chars() {
         let word = format!("{letter}{letter}");
         let emojis = spell(&word).unwrap_or_default();
         assert_eq!(emojis.len(), 2, "{word}");
         assert_ne!(emojis[0], emojis[1], "{word}");
      }
      assert_eq!(spell("zz").unwrap_or_default(), ["🇿", "💤"]);
      assert_eq!(spell("ZZZ"), None);
   }

   #[test]
   fn no_sign_stands_for_two_letters() {
      let mut seen = Vec::new();
      for letter in '!'..='Z' {
         for emoji in choices_for(letter) {
            assert!(!seen.contains(&emoji), "{letter} {emoji}");
            seen.push(emoji);
         }
      }
   }

   #[test]
   fn hash_and_star_are_keycaps() {
      assert_eq!(spell("#1*").unwrap_or_default(), ["#️⃣", "1️⃣", "*️⃣"]);
      assert_eq!(spell("##"), None);
      assert_eq!(split("#️⃣*️⃣"), ["#️⃣", "*️⃣"]);
   }
}
