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

const LONGEST_INPUT: usize = 1000;
const STRIKE: char = '\u{0336}';
const UNDERLINE: char = '\u{0332}';

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
   Bold,
   Italic,
   BoldItalic,
   SansBold,
   Script,
   DoubleStruck,
   Monospace,
   SmallCaps,
   Fullwidth,
   Circled,
   Strikethrough,
   Underline,
   Plain,
}

const STYLES: [(Style, &str, &str); 13] = [
   (Style::Bold, "bold", "Bold"),
   (Style::Italic, "italic", "Italic"),
   (Style::BoldItalic, "bold-italic", "Bold italic"),
   (Style::SansBold, "sans-bold", "Bold without serifs"),
   (Style::Script, "script", "Handwriting"),
   (Style::DoubleStruck, "double-struck", "Outlined"),
   (Style::Monospace, "monospace", "Typewriter"),
   (Style::SmallCaps, "small-caps", "Small capitals"),
   (Style::Fullwidth, "fullwidth", "Wide"),
   (Style::Circled, "circled", "Circled"),
   (Style::Strikethrough, "strikethrough", "Struck through"),
   (Style::Underline, "underline", "Underlined"),
   (Style::Plain, "plain", "Back to plain text"),
];

const SMALL_CAPS: [char; 26] = [
   'ᴀ', 'ʙ', 'ᴄ', 'ᴅ', 'ᴇ', 'ꜰ', 'ɢ', 'ʜ', 'ɪ', 'ᴊ', 'ᴋ', 'ʟ', 'ᴍ', 'ɴ', 'ᴏ', 'ᴘ', 'ǫ', 'ʀ', 'ꜱ', 'ᴛ',
   'ᴜ', 'ᴠ', 'ᴡ', 'x', 'ʏ', 'ᴢ',
];

const SCRIPT_GAPS: [(char, char); 11] = [
   ('B', 'ℬ'),
   ('E', 'ℰ'),
   ('F', 'ℱ'),
   ('H', 'ℋ'),
   ('I', 'ℐ'),
   ('L', 'ℒ'),
   ('M', 'ℳ'),
   ('R', 'ℛ'),
   ('e', 'ℯ'),
   ('g', 'ℊ'),
   ('o', 'ℴ'),
];

const DOUBLE_STRUCK_GAPS: [(char, char); 7] = [
   ('C', 'ℂ'),
   ('H', 'ℍ'),
   ('N', 'ℕ'),
   ('P', 'ℙ'),
   ('Q', 'ℚ'),
   ('R', 'ℝ'),
   ('Z', 'ℤ'),
];

const ITALIC_GAPS: [(char, char); 1] = [('h', 'ℎ')];

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn offset(base: u32, index: u32) -> Option<char> {
   char::from_u32(base + index)
}

fn alphabet(letter: char, upper: u32, lower: u32, digits: Option<u32>, gaps: &[(char, char)]) -> Option<char> {
   if let Some((_, special)) = gaps.iter().find(|(plain, _)| *plain == letter) {
      return Some(*special);
   }
   match letter {
      'A'..='Z' => offset(upper, u32::from(letter) - u32::from('A')),
      'a'..='z' => offset(lower, u32::from(letter) - u32::from('a')),
      '0'..='9' => digits.and_then(|base| offset(base, u32::from(letter) - u32::from('0'))),
      _ => None,
   }
}

fn styled_char(letter: char, style: Style) -> Option<char> {
   match style {
      Style::Bold => alphabet(letter, 0x1D400, 0x1D41A, Some(0x1D7CE), &[]),
      Style::Italic => alphabet(letter, 0x1D434, 0x1D44E, None, &ITALIC_GAPS),
      Style::BoldItalic => alphabet(letter, 0x1D468, 0x1D482, None, &[]),
      Style::SansBold => alphabet(letter, 0x1D5D4, 0x1D5EE, Some(0x1D7EC), &[]),
      Style::Script => alphabet(letter, 0x1D49C, 0x1D4B6, None, &SCRIPT_GAPS),
      Style::DoubleStruck => alphabet(letter, 0x1D538, 0x1D552, Some(0x1D7D8), &DOUBLE_STRUCK_GAPS),
      Style::Monospace => alphabet(letter, 0x1D670, 0x1D68A, Some(0x1D7F6), &[]),
      Style::SmallCaps => {
         letter
            .is_ascii_lowercase()
            .then(|| SMALL_CAPS[(u32::from(letter) - u32::from('a')) as usize])
      },
      Style::Fullwidth => {
         match letter {
            ' ' => Some('\u{3000}'),
            '!'..='~' => char::from_u32(u32::from(letter) + 0xFEE0),
            _ => None,
         }
      },
      Style::Circled => {
         match letter {
            'A'..='Z' => offset(0x24B6, u32::from(letter) - u32::from('A')),
            'a'..='z' => offset(0x24D0, u32::from(letter) - u32::from('a')),
            '0' => Some('⓪'),
            '1'..='9' => offset(0x2460, u32::from(letter) - u32::from('1')),
            _ => None,
         }
      },
      Style::Strikethrough | Style::Underline | Style::Plain => None,
   }
}

const PLAIN_SOURCES: [Style; 10] = [
   Style::Bold,
   Style::Italic,
   Style::BoldItalic,
   Style::SansBold,
   Style::Script,
   Style::DoubleStruck,
   Style::Monospace,
   Style::SmallCaps,
   Style::Fullwidth,
   Style::Circled,
];

fn plain_char(letter: char) -> char {
   if letter == '\u{3000}' {
      return ' ';
   }
   for style in PLAIN_SOURCES {
      for plain in (' '..='~').filter(char::is_ascii_graphic) {
         if styled_char(plain, style) == Some(letter) {
            return plain;
         }
      }
   }
   letter
}

fn restyle(text: &str, style: Style) -> String {
   match style {
      Style::Plain => {
         text
            .chars()
            .filter(|letter| *letter != STRIKE && *letter != UNDERLINE)
            .map(plain_char)
            .collect()
      },
      Style::Strikethrough | Style::Underline => {
         let mark = if style == Style::Strikethrough { STRIKE } else { UNDERLINE };
         let mut out = String::with_capacity(text.len() * 3);
         for letter in text.chars() {
            out.push(letter);
            if !letter.is_whitespace() {
               out.push(mark);
            }
         }
         out
      },
      _ => text.chars().map(|letter| styled_char(letter, style).unwrap_or(letter)).collect(),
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
         description: "The text to restyle".to_owned(),
         kind: OptionKind::Text,
         required: true,
         max_length: Some(LONGEST_INPUT as u32),
         ..Default::default()
      },
      CommandOption {
         name: "style".to_owned(),
         description: "How the text should look".to_owned(),
         kind: OptionKind::Text,
         required: true,
         choices: STYLES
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

struct TextStyler;

#[velacord_sdk::plugin(
   grants: [],
   description: "Turns text into bold, italic, small capitals and other letter styles with /style, ready to send anywhere",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for TextStyler {
   async fn init() -> Result<(), String> {
      let command = declare_command(0, "style", "Restyle text with bold, italic, small capitals and more", None, &shape())
         .map_err(|err| format!("no /style: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn invoked(_tag: u32, invocation: Invocation, _place: Place) -> Outcome {
      let Some(text) = text_of(&invocation, "text").filter(|text| !text.trim().is_empty()) else {
         toast("Type the text you want to restyle");
         return Outcome::None;
      };
      let picked = text_of(&invocation, "style").unwrap_or_default();
      let Some((style, _, label)) = STYLES.iter().find(|(_, value, _)| *value == picked) else {
         toast("Pick a style from the list");
         return Outcome::None;
      };
      let text: String = text.chars().take(LONGEST_INPUT).collect();
      let styled = restyle(&text, *style);
      match insert_composer(&styled) {
         Ok(()) => toast(&format!("{label} text is in the message box")),
         Err(err) => {
            write(Level::Info, &format!("text-styler: insert: {}", err.name()));
            copy(&styled);
            toast(&format!("{label} text copied"));
         },
      }
      Outcome::None
   }
}
