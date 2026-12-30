use crate::Id;

const LETTERS_PER_NAME: usize = 32;
const LONGEST: usize = LETTERS_PER_NAME + 25;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Custom {
   pub name:  String,
   pub id:    Id,
   pub moves: bool,
}

impl Custom {
   #[must_use]
   pub fn at_start(text: &str) -> Option<(Self, usize)> {
      let end = text
         .bytes()
         .take(LONGEST)
         .position(|letter| letter == b'>')?;
      let mut parts = text[..end].split(':');
      let moves = match parts.next()? {
         "<" => false,
         "<a" => true,
         _ => return None,
      };
      let name = parts.next().filter(|name| is_name(name))?;
      let id = parts.next()?.parse().ok()?;
      let emoji = Self {
         name: name.to_owned(),
         id,
         moves,
      };
      parts.next().is_none().then_some((emoji, end + 1))
   }

   #[must_use]
   pub fn code(&self) -> String {
      let moves = if self.moves { "a" } else { "" };
      format!("<{moves}:{}:{}>", self.name, self.id)
   }

   #[must_use]
   pub fn picture(&self, size: u32) -> String {
      picture(self.id, self.moves, size)
   }
}

fn is_name(name: &str) -> bool {
   let plain = |letter: u8| letter == b'_' || letter.is_ascii_alphanumeric();
   (1..=LETTERS_PER_NAME).contains(&name.len()) && name.bytes().all(plain)
}

#[must_use]
pub fn picture(id: Id, moves: bool, size: u32) -> String {
   let ending = if moves { "gif" } else { "png" };
   format!("https://cdn.discordapp.com/emojis/{id}.{ending}?size={size}")
}

#[must_use]
pub fn find(text: &str) -> Vec<Custom> {
   let starts = text.match_indices('<');
   let found = starts.filter_map(|(start, _)| Custom::at_start(&text[start..]));
   found.map(|(emoji, _)| emoji).collect()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn emojis_are_found_between_words() {
      let text = "hi <:cat_1:12> and <a:Party:7><:cat_1:12> <b";
      let codes: Vec<String> = find(text).iter().map(Custom::code).collect();
      assert_eq!(codes, ["<:cat_1:12>", "<a:Party:7>", "<:cat_1:12>"]);
      assert!(find(text)[1].picture(64).ends_with("/7.gif?size=64"));
   }

   #[test]
   fn other_marks_are_no_emojis() {
      for text in [
         "<@12>",
         "<::12>",
         "<:cat:>",
         "<:cat:1:2>",
         "<:two words:3>",
         "<:cat:x>",
         "<b:cat:1>",
         "<:cat:12",
         "<é:a:1>",
      ] {
         assert_eq!(find(text), [], "{text}");
      }
      let long = format!("<:{}:1>", "a".repeat(33));
      assert_eq!(find(&long), []);
   }
}
