use std::cell::RefCell;

use velacord::plugin::{
   commands::{
      Choice,
      ChoiceValue,
      Command,
      CommandOption,
      CommandShape,
      Invocation,
      OptionKind,
      OptionValue,
      Outcome,
      declare_command,
   },
   log::{
      Level,
      write,
   },
   types::Place,
   ui::{
      copy,
      insert_composer,
      toast,
   },
};

const LONGEST_INPUT: usize = 40;
const LONGEST_MESSAGE: usize = 2000;
const ROWS: usize = 5;

const GLYPHS: [(char, [&str; ROWS]); 41] = [
   ('A', [".###.", "#...#", "#####", "#...#", "#...#"]),
   ('B', ["####.", "#...#", "####.", "#...#", "####."]),
   ('C', [".####", "#....", "#....", "#....", ".####"]),
   ('D', ["####.", "#...#", "#...#", "#...#", "####."]),
   ('E', ["#####", "#....", "####.", "#....", "#####"]),
   ('F', ["#####", "#....", "####.", "#....", "#...."]),
   ('G', [".####", "#....", "#..##", "#...#", ".###."]),
   ('H', ["#...#", "#...#", "#####", "#...#", "#...#"]),
   ('I', ["#####", "..#..", "..#..", "..#..", "#####"]),
   ('J', ["..###", "...#.", "...#.", "#..#.", ".##.."]),
   ('K', ["#...#", "#..#.", "###..", "#..#.", "#...#"]),
   ('L', ["#....", "#....", "#....", "#....", "#####"]),
   ('M', ["#...#", "##.##", "#.#.#", "#...#", "#...#"]),
   ('N', ["#...#", "##..#", "#.#.#", "#..##", "#...#"]),
   ('O', [".###.", "#...#", "#...#", "#...#", ".###."]),
   ('P', ["####.", "#...#", "####.", "#....", "#...."]),
   ('Q', [".###.", "#...#", "#.#.#", "#..#.", ".##.#"]),
   ('R', ["####.", "#...#", "####.", "#..#.", "#...#"]),
   ('S', [".####", "#....", ".###.", "....#", "####."]),
   ('T', ["#####", "..#..", "..#..", "..#..", "..#.."]),
   ('U', ["#...#", "#...#", "#...#", "#...#", ".###."]),
   ('V', ["#...#", "#...#", "#...#", ".#.#.", "..#.."]),
   ('W', ["#...#", "#...#", "#.#.#", "##.##", "#...#"]),
   ('X', ["#...#", ".#.#.", "..#..", ".#.#.", "#...#"]),
   ('Y', ["#...#", ".#.#.", "..#..", "..#..", "..#.."]),
   ('Z', ["#####", "...#.", "..#..", ".#...", "#####"]),
   ('0', [".###.", "#..##", "#.#.#", "##..#", ".###."]),
   ('1', ["..#..", ".##..", "..#..", "..#..", ".###."]),
   ('2', [".###.", "#...#", "..##.", ".#...", "#####"]),
   ('3', ["####.", "....#", ".###.", "....#", "####."]),
   ('4', ["#..#.", "#..#.", "#####", "...#.", "...#."]),
   ('5', ["#####", "#....", "####.", "....#", "####."]),
   ('6', [".###.", "#....", "####.", "#...#", ".###."]),
   ('7', ["#####", "...#.", "..#..", ".#...", ".#..."]),
   ('8', [".###.", "#...#", ".###.", "#...#", ".###."]),
   ('9', [".###.", "#...#", ".####", "....#", ".###."]),
   ('!', ["#", "#", "#", ".", "#"]),
   ('?', [".###.", "#...#", "..##.", ".....", "..#.."]),
   ('.', [".", ".", ".", ".", "#"]),
   ('-', ["...", "...", "###", "...", "..."]),
   (' ', ["..", "..", "..", "..", ".."]),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
   Blocks,
   Hashes,
   Emoji,
}

const LOOKS: [(Look, &str, &str); 3] = [
   (Look::Blocks, "blocks", "Solid blocks"),
   (Look::Hashes, "hashes", "Hash signs"),
   (Look::Emoji, "emoji", "Emoji squares"),
];

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn glyph(letter: char) -> Option<&'static [&'static str; ROWS]> {
   let upper = letter.to_ascii_uppercase();
   GLYPHS.iter().find(|(known, _)| *known == upper).map(|(_, rows)| rows)
}

fn line_width(look: Look) -> usize {
   match look {
      Look::Emoji => 18,
      Look::Blocks | Look::Hashes => 40,
   }
}

fn glyph_width(letter: char) -> usize {
   glyph(letter).map_or(0, |rows| rows[0].len() + 1)
}

fn lines_of(text: &str, look: Look) -> Vec<String> {
   let most = line_width(look);
   let mut lines: Vec<String> = Vec::new();
   let mut current = String::new();
   let mut width = 0;
   for word in text.split_whitespace() {
      let word_width: usize = word.chars().map(glyph_width).sum();
      let gap = if current.is_empty() { 0 } else { glyph_width(' ') };
      if !current.is_empty() && width + gap + word_width > most {
         lines.push(std::mem::take(&mut current));
         width = 0;
      }
      if !current.is_empty() {
         current.push(' ');
         width += glyph_width(' ');
      }
      current.push_str(word);
      width += word_width;
   }
   if !current.is_empty() {
      lines.push(current);
   }
   lines
}

fn draw(line: &str, look: Look) -> Vec<String> {
   let (full, empty) = match look {
      Look::Blocks => ("█", " "),
      Look::Hashes => ("#", " "),
      Look::Emoji => ("🟦", "⬛"),
   };
   (0..ROWS)
      .map(|row| {
         let mut out = String::new();
         let mut first = true;
         for letter in line.chars() {
            let Some(rows) = glyph(letter) else {
               continue;
            };
            if !first {
               out.push_str(empty);
            }
            first = false;
            for cell in rows[row].chars() {
               out.push_str(if cell == '#' { full } else { empty });
            }
         }
         if look == Look::Emoji { out } else { out.trim_end().to_owned() }
      })
      .collect()
}

fn banner(text: &str, look: Look) -> Option<String> {
   if !text.chars().any(|letter| letter != ' ' && glyph(letter).is_some()) {
      return None;
   }
   let lines = lines_of(text, look);
   if lines.is_empty() {
      return None;
   }
   let drawn = lines
      .iter()
      .map(|line| draw(line, look).join("\n"))
      .collect::<Vec<_>>();
   Some(match look {
      Look::Emoji => drawn.join("\n\n"),
      Look::Blocks | Look::Hashes => format!("```\n{}\n```", drawn.join("\n\n")),
   })
}

fn text_of(invocation: &Invocation, name: &str) -> Option<String> {
   invocation.arguments.iter().find_map(|argument| {
      match &argument.value {
         OptionValue::Text(text) if argument.name == name => Some(text.clone()),
         _ => None,
      }
   })
}

fn shape() -> CommandShape {
   CommandShape::Options(vec![
      CommandOption {
         name: "text".to_owned(),
         description: "A short word or two, letters and numbers work best".to_owned(),
         kind: OptionKind::Text,
         required: true,
         max_length: Some(LONGEST_INPUT as u32),
         ..Default::default()
      },
      CommandOption {
         name: "look".to_owned(),
         description: "What the big letters are made of".to_owned(),
         kind: OptionKind::Text,
         required: false,
         choices: LOOKS
            .iter()
            .map(|(_, value, label)| {
               Choice {
                  name:  (*label).to_owned(),
                  value: ChoiceValue::Text((*value).to_owned()),
               }
            })
            .collect(),
         ..Default::default()
      },
   ])
}

struct AsciiBanner;

#[velacord_sdk::plugin(
   grants: [],
   description: "Adds /banner, which writes a short word in huge letters made of blocks or emoji squares",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for AsciiBanner {
   async fn init() -> Result<(), String> {
      let command = declare_command(0, "banner", "Write a word in huge letters", None, &shape())
         .map_err(|err| format!("no /banner: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn invoked(_tag: u32, invocation: Invocation, _place: Place) -> Outcome {
      let text: String = text_of(&invocation, "text").unwrap_or_default().chars().take(LONGEST_INPUT).collect();
      let picked = text_of(&invocation, "look").unwrap_or_default();
      let look = LOOKS
         .iter()
         .find(|(_, value, _)| *value == picked)
         .map_or(Look::Blocks, |(look, _, _)| *look);
      let Some(result) = banner(&text, look) else {
         toast("Type a word with letters or numbers");
         return Outcome::None;
      };
      if result.chars().count() > LONGEST_MESSAGE {
         toast("That's too long for one message. Try fewer letters");
         return Outcome::None;
      }
      match insert_composer(&result) {
         Ok(()) => toast("Your banner is in the message box"),
         Err(err) => {
            write(Level::Info, &format!("ascii-banner: insert: {}", err.name()));
            copy(&result);
            toast("Banner copied");
         },
      }
      Outcome::None
   }
}
