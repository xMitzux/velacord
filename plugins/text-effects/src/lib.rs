mod words;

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
   host::now,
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

use crate::words::{
   Dice,
   map_words,
};

const LONGEST_INPUT: usize = 500;
const LONGEST_MESSAGE: usize = 2000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
   Mock,
   Clap,
   UpsideDown,
   Zalgo,
   Spaced,
   EmojiLetters,
   Spoilers,
   Leet,
   Morse,
   Tiny,
}

const EFFECTS: [(Effect, &str, &str); 10] = [
   (Effect::Mock, "mock", "mOcKiNg CaSe"),
   (Effect::Clap, "clap", "Clap 👏 between 👏 words"),
   (Effect::UpsideDown, "upside-down", "Upside down"),
   (Effect::Zalgo, "zalgo", "Glitchy zalgo"),
   (Effect::Spaced, "spaced", "S p a c e d  o u t"),
   (Effect::EmojiLetters, "emoji", "Emoji letters"),
   (Effect::Spoilers, "spoilers", "Every word a spoiler"),
   (Effect::Leet, "leet", "1337 speak"),
   (Effect::Morse, "morse", "Morse code"),
   (Effect::Tiny, "tiny", "Tiny raised letters"),
];

const MORSE: [&str; 36] = [
   ".-", "-...", "-.-.", "-..", ".", "..-.", "--.", "....", "..", ".---", "-.-", ".-..", "--", "-.", "---", ".--.",
   "--.-", ".-.", "...", "-", "..-", "...-", ".--", "-..-", "-.--", "--..", "-----", ".----", "..---", "...--",
   "....-", ".....", "-....", "--...", "---..", "----.",
];

const TINY: [char; 26] = [
   'ᵃ', 'ᵇ', 'ᶜ', 'ᵈ', 'ᵉ', 'ᶠ', 'ᵍ', 'ʰ', 'ⁱ', 'ʲ', 'ᵏ', 'ˡ', 'ᵐ', 'ⁿ', 'ᵒ', 'ᵖ', 'ᑫ', 'ʳ', 'ˢ', 'ᵗ', 'ᵘ', 'ᵛ',
   'ʷ', 'ˣ', 'ʸ', 'ᶻ',
];

const TINY_DIGITS: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];

const FLIPPED: [(char, char); 45] = [
   ('a', 'ɐ'), ('b', 'q'), ('c', 'ɔ'), ('d', 'p'), ('e', 'ǝ'), ('f', 'ɟ'), ('g', 'ƃ'), ('h', 'ɥ'), ('i', 'ᴉ'),
   ('j', 'ɾ'), ('k', 'ʞ'), ('l', 'l'), ('m', 'ɯ'), ('n', 'u'), ('o', 'o'), ('p', 'd'), ('q', 'b'), ('r', 'ɹ'),
   ('s', 's'), ('t', 'ʇ'), ('u', 'n'), ('v', 'ʌ'), ('w', 'ʍ'), ('x', 'x'), ('y', 'ʎ'), ('z', 'z'), ('1', 'Ɩ'),
   ('2', 'ᄅ'), ('3', 'Ɛ'), ('4', 'ㄣ'), ('5', 'ϛ'), ('6', '9'), ('7', 'ㄥ'), ('8', '8'), ('9', '6'), ('0', '0'),
   ('.', '˙'), (',', '\''), ('\'', ','), ('"', '„'), ('!', '¡'), ('?', '¿'), ('(', ')'), (')', '('), ('&', '⅋'),
];

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn mock(text: &str) -> String {
   let mut upper = false;
   text
      .chars()
      .map(|letter| {
         if letter.is_alphabetic() {
            upper = !upper;
            if upper { letter.to_uppercase().collect::<String>() } else { letter.to_lowercase().collect() }
         } else {
            letter.to_string()
         }
      })
      .collect()
}

fn upside_down(text: &str) -> String {
   text
      .chars()
      .rev()
      .map(|letter| {
         let lower = letter.to_ascii_lowercase();
         FLIPPED
            .iter()
            .find(|(plain, _)| *plain == lower)
            .map_or(letter, |(_, flipped)| *flipped)
      })
      .collect()
}

fn zalgo(text: &str) -> String {
   let mut dice = Dice::new(now());
   let mut out = String::with_capacity(text.len() * 4);
   for letter in text.chars() {
      out.push(letter);
      if letter.is_alphanumeric() {
         for _ in 0..2 + dice.below(3) {
            let mark = 0x300 + u32::try_from(dice.below(0x70)).unwrap_or(0);
            out.extend(char::from_u32(mark));
         }
      }
   }
   out
}

fn spaced(text: &str) -> String {
   text
      .split_whitespace()
      .map(|word| word.chars().map(String::from).collect::<Vec<_>>().join(" "))
      .collect::<Vec<_>>()
      .join("   ")
}

fn emoji_letters(text: &str) -> String {
   let mut out = String::new();
   for letter in text.chars() {
      let lower = letter.to_ascii_lowercase();
      match lower {
         'a'..='z' => {
            out.extend(char::from_u32(0x1F1E6 + (u32::from(lower) - u32::from('a'))));
            out.push('\u{200B}');
         },
         '0'..='9' => {
            out.push(lower);
            out.push_str("\u{FE0F}\u{20E3}");
         },
         '!' => out.push('❗'),
         '?' => out.push('❓'),
         ' ' => out.push_str("   "),
         other => out.push(other),
      }
   }
   out
}

fn leet(text: &str) -> String {
   map_words(text, |word| {
      word
         .chars()
         .map(|letter| {
            match letter.to_ascii_lowercase() {
               'a' => '4',
               'e' => '3',
               'i' => '1',
               'o' => '0',
               's' => '5',
               't' => '7',
               'g' => '9',
               _ => letter,
            }
         })
         .collect()
   })
}

fn morse(text: &str) -> String {
   text
      .split_whitespace()
      .map(|word| {
         word
            .chars()
            .filter_map(|letter| {
               let lower = letter.to_ascii_lowercase();
               match lower {
                  'a'..='z' => Some(MORSE[(u32::from(lower) - u32::from('a')) as usize]),
                  '0'..='9' => Some(MORSE[26 + (u32::from(lower) - u32::from('0')) as usize]),
                  _ => None,
               }
            })
            .collect::<Vec<_>>()
            .join(" ")
      })
      .filter(|word| !word.is_empty())
      .collect::<Vec<_>>()
      .join(" / ")
}

fn tiny(text: &str) -> String {
   text
      .chars()
      .map(|letter| {
         let lower = letter.to_ascii_lowercase();
         match lower {
            'a'..='z' => TINY[(u32::from(lower) - u32::from('a')) as usize],
            '0'..='9' => TINY_DIGITS[(u32::from(lower) - u32::from('0')) as usize],
            _ => letter,
         }
      })
      .collect()
}

fn apply(effect: Effect, text: &str) -> String {
   match effect {
      Effect::Mock => map_words(text, mock),
      Effect::Clap => {
         let words: Vec<&str> = text.split_whitespace().collect();
         if words.len() < 2 { format!("👏 {} 👏", text.trim()) } else { words.join(" 👏 ") }
      },
      Effect::UpsideDown => upside_down(text),
      Effect::Zalgo => zalgo(text),
      Effect::Spaced => spaced(text),
      Effect::EmojiLetters => emoji_letters(text),
      Effect::Spoilers => {
         text
            .split_whitespace()
            .map(|word| format!("||{word}||"))
            .collect::<Vec<_>>()
            .join(" ")
      },
      Effect::Leet => leet(text),
      Effect::Morse => morse(text),
      Effect::Tiny => map_words(text, tiny),
   }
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
         description: "The text to change".to_owned(),
         kind: OptionKind::Text,
         required: true,
         max_length: Some(LONGEST_INPUT as u32),
         ..Default::default()
      },
      CommandOption {
         name: "effect".to_owned(),
         description: "Which effect to use".to_owned(),
         kind: OptionKind::Text,
         required: true,
         choices: EFFECTS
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

struct TextEffects;

#[velacord_sdk::plugin(
   grants: [],
   description: "Adds /fx for fun text effects like mOcKiNg case, clapping, upside down, zalgo, emoji letters and Morse code",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for TextEffects {
   async fn init() -> Result<(), String> {
      let command = declare_command(0, "fx", "Put a fun effect on text", None, &shape())
         .map_err(|err| format!("no /fx: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn invoked(_tag: u32, invocation: Invocation, _place: Place) -> Outcome {
      let Some(text) = text_of(&invocation, "text").filter(|text| !text.trim().is_empty()) else {
         toast("Type the text you want to change");
         return Outcome::None;
      };
      let picked = text_of(&invocation, "effect").unwrap_or_default();
      let Some((effect, _, _)) = EFFECTS.iter().find(|(_, value, _)| *value == picked) else {
         toast("Pick an effect from the list");
         return Outcome::None;
      };
      let text: String = text.chars().take(LONGEST_INPUT).collect();
      let result = apply(*effect, &text);
      if result.trim().is_empty() {
         toast("That effect has nothing to show for this text");
         return Outcome::None;
      }
      if result.chars().count() > LONGEST_MESSAGE {
         toast("That gets too long for one message. Try a shorter text");
         return Outcome::None;
      }
      match insert_composer(&result) {
         Ok(()) => toast("Done, it's in the message box"),
         Err(err) => {
            write(Level::Info, &format!("text-effects: insert: {}", err.name()));
            copy(&result);
            toast("Copied");
         },
      }
      Outcome::None
   }
}
