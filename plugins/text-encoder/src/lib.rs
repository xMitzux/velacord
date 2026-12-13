mod sha256;

use std::cell::RefCell;

use velacord::plugin::{
   commands::{
      Branch,
      Choice,
      ChoiceValue,
      Command,
      CommandOption,
      CommandShape,
      Invocation,
      OptionKind,
      OptionValue,
      Outcome,
      Subcommand,
      declare_command,
   },
   types::Place,
   ui::{
      copy,
      toast,
   },
};

const LONGEST_INPUT: u32 = 4000;
const LONGEST_SHOWN: usize = 1800;
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const BASE64_URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
   Base64,
   Base64Url,
   Hex,
   Binary,
   Url,
   Rot13,
   Reverse,
   Unicode,
   Sha256,
}

const FORMATS: [(Format, &str, &str); 9] = [
   (Format::Base64, "base64", "Base64"),
   (Format::Base64Url, "base64url", "Base64 for links"),
   (Format::Hex, "hex", "Hex"),
   (Format::Binary, "binary", "Binary"),
   (Format::Url, "url", "Link encoding (%20)"),
   (Format::Rot13, "rot13", "ROT13"),
   (Format::Reverse, "reverse", "Reversed"),
   (Format::Unicode, "unicode", "Unicode escapes (\\u)"),
   (Format::Sha256, "sha256", "SHA-256 fingerprint"),
];

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn base64_encode(bytes: &[u8], alphabet: &[u8; 64], pad: bool) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let joined = chunk.iter().enumerate().fold(0u32, |all, (index, byte)| all | u32::from(*byte) << (16 - 8 * index));
      for index in 0..4 {
         if index <= chunk.len() {
            out.push(char::from(alphabet[((joined >> (18 - 6 * index)) & 63) as usize]));
         } else if pad {
            out.push('=');
         }
      }
   }
   out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
   let cleaned: Vec<u8> = text.bytes().filter(|byte| !byte.is_ascii_whitespace() && *byte != b'=').collect();
   if cleaned.is_empty() || cleaned.len() % 4 == 1 {
      return None;
   }
   let value = |byte: u8| -> Option<u32> {
      BASE64
         .iter()
         .position(|known| *known == byte)
         .or_else(|| BASE64_URL.iter().position(|known| *known == byte))
         .map(|index| index as u32)
   };
   let mut out = Vec::with_capacity(cleaned.len() * 3 / 4);
   for chunk in cleaned.chunks(4) {
      let mut joined = 0u32;
      for (index, byte) in chunk.iter().enumerate() {
         joined |= value(*byte)? << (18 - 6 * index);
      }
      for index in 0..chunk.len() - 1 {
         out.push((joined >> (16 - 8 * index)) as u8);
      }
   }
   Some(out)
}

fn hex_decode(text: &str) -> Option<Vec<u8>> {
   let cleaned: String = text
      .trim()
      .trim_start_matches("0x")
      .chars()
      .filter(|letter| !letter.is_whitespace() && *letter != ':')
      .collect();
   if cleaned.is_empty() || cleaned.len() % 2 != 0 {
      return None;
   }
   (0..cleaned.len())
      .step_by(2)
      .map(|start| u8::from_str_radix(cleaned.get(start..start + 2)?, 16).ok())
      .collect()
}

fn binary_decode(text: &str) -> Option<Vec<u8>> {
   let cleaned: String = text.chars().filter(|letter| !letter.is_whitespace()).collect();
   if cleaned.is_empty() || cleaned.len() % 8 != 0 || !cleaned.chars().all(|letter| letter == '0' || letter == '1') {
      return None;
   }
   (0..cleaned.len()).step_by(8).map(|start| u8::from_str_radix(&cleaned[start..start + 8], 2).ok()).collect()
}

fn url_encode(text: &str) -> String {
   let mut out = String::with_capacity(text.len() * 3);
   for byte in text.bytes() {
      if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
         out.push(char::from(byte));
      } else {
         out.push_str(&format!("%{byte:02X}"));
      }
   }
   out
}

fn url_decode(text: &str) -> Option<Vec<u8>> {
   let bytes = text.as_bytes();
   let mut out = Vec::with_capacity(bytes.len());
   let mut index = 0;
   while index < bytes.len() {
      match bytes[index] {
         b'%' => {
            let pair = text.get(index + 1..index + 3)?;
            out.push(u8::from_str_radix(pair, 16).ok()?);
            index += 3;
         },
         b'+' => {
            out.push(b' ');
            index += 1;
         },
         other => {
            out.push(other);
            index += 1;
         },
      }
   }
   Some(out)
}

fn rot13(text: &str) -> String {
   text
      .chars()
      .map(|letter| {
         match letter {
            'a'..='z' => char::from((letter as u8 - b'a' + 13) % 26 + b'a'),
            'A'..='Z' => char::from((letter as u8 - b'A' + 13) % 26 + b'A'),
            other => other,
         }
      })
      .collect()
}

fn unicode_encode(text: &str) -> String {
   let mut out = String::new();
   for unit in text.encode_utf16() {
      if (0x20..0x7F).contains(&unit) && unit != u16::from(b'\\') {
         out.push(char::from(unit as u8));
      } else {
         out.push_str(&format!("\\u{unit:04x}"));
      }
   }
   out
}

fn unicode_decode(text: &str) -> Option<String> {
   let mut units: Vec<u16> = Vec::new();
   let mut rest = text;
   let mut found = false;
   while !rest.is_empty() {
      if let Some(after) = rest.strip_prefix("\\u").or_else(|| rest.strip_prefix("\\U")) {
         let digits = after.get(..4)?;
         units.push(u16::from_str_radix(digits, 16).ok()?);
         rest = &after[4..];
         found = true;
      } else {
         let letter = rest.chars().next()?;
         let mut buffer = [0u16; 2];
         units.extend_from_slice(letter.encode_utf16(&mut buffer));
         rest = &rest[letter.len_utf8()..];
      }
   }
   if !found {
      return None;
   }
   String::from_utf16(&units).ok()
}

fn encode(text: &str, format: Format) -> String {
   match format {
      Format::Base64 => base64_encode(text.as_bytes(), BASE64, true),
      Format::Base64Url => base64_encode(text.as_bytes(), BASE64_URL, false),
      Format::Hex => text.bytes().map(|byte| format!("{byte:02x}")).collect(),
      Format::Binary => text.bytes().map(|byte| format!("{byte:08b}")).collect::<Vec<_>>().join(" "),
      Format::Url => url_encode(text),
      Format::Rot13 => rot13(text),
      Format::Reverse => text.chars().rev().collect(),
      Format::Unicode => unicode_encode(text),
      Format::Sha256 => {
         let mut hasher = sha256::Sha256::default();
         hasher.update(text.as_bytes());
         sha256::hex(&hasher.finish())
      },
   }
}

fn as_text(bytes: Option<Vec<u8>>) -> Result<String, &'static str> {
   let bytes = bytes.ok_or("bad")?;
   String::from_utf8(bytes).map_err(|_| "binary")
}

fn decode(text: &str, format: Format) -> Result<String, &'static str> {
   match format {
      Format::Base64 | Format::Base64Url => as_text(base64_decode(text)),
      Format::Hex => as_text(hex_decode(text)),
      Format::Binary => as_text(binary_decode(text)),
      Format::Url => as_text(url_decode(text)),
      Format::Rot13 => Ok(rot13(text)),
      Format::Reverse => Ok(text.chars().rev().collect()),
      Format::Unicode => unicode_decode(text).ok_or("bad"),
      Format::Sha256 => Err("one-way"),
   }
}

fn detect(text: &str) -> Option<(Format, String)> {
   let trimmed = text.trim();
   let order = [Format::Unicode, Format::Binary, Format::Hex, Format::Url, Format::Base64];
   for format in order {
      let fits = match format {
         Format::Unicode => trimmed.contains("\\u"),
         Format::Url => trimmed.contains('%'),
         Format::Hex => trimmed.chars().filter(|letter| !letter.is_whitespace()).count() >= 4,
         Format::Base64 => trimmed.len() >= 4,
         _ => true,
      };
      if !fits {
         continue;
      }
      if let Ok(plain) = decode(trimmed, format)
         && !plain.is_empty()
         && plain.chars().all(|letter| !letter.is_control() || letter.is_whitespace())
         && plain != trimmed
      {
         return Some((format, plain));
      }
   }
   None
}

fn label_of(format: Format) -> &'static str {
   FORMATS.iter().find(|(known, ..)| *known == format).map_or("Text", |(_, _, label)| label)
}

fn text_of(invocation: &Invocation, name: &str) -> Option<String> {
   invocation.arguments.iter().find_map(|argument| {
      match &argument.value {
         OptionValue::Text(text) if argument.name == name => Some(text.clone()),
         _ => None,
      }
   })
}

fn deliver(title: &str, result: &str) -> Outcome {
   copy(result);
   toast("Result copied");
   if result.chars().count() > LONGEST_SHOWN {
      return Outcome::Reply(format!("**{title}**\nThe result is too long to show here, so it is only on your clipboard."));
   }
   if result.contains("```") {
      Outcome::Reply(format!("**{title}** (also on your clipboard)\n{result}"))
   } else {
      Outcome::Reply(format!("**{title}** (also on your clipboard)\n```\n{result}\n```"))
   }
}

fn format_option(with_auto: bool, encoding: bool) -> CommandOption {
   let mut choices: Vec<Choice> = Vec::new();
   if with_auto {
      choices.push(Choice {
         name:  "Find out by itself".to_owned(),
         value: ChoiceValue::Text("auto".to_owned()),
      });
   }
   choices.extend(
      FORMATS
         .iter()
         .filter(|(format, ..)| encoding || *format != Format::Sha256)
         .map(|(_, value, label)| {
            Choice {
               name:  (*label).to_owned(),
               value: ChoiceValue::Text((*value).to_owned()),
            }
         }),
   );
   CommandOption {
      name: "format".to_owned(),
      description: "Which format to use".to_owned(),
      kind: OptionKind::Text,
      required: !with_auto,
      choices,
      ..Default::default()
   }
}

fn text_option(description: &str) -> CommandOption {
   CommandOption {
      name: "text".to_owned(),
      description: description.to_owned(),
      kind: OptionKind::Text,
      required: true,
      max_length: Some(LONGEST_INPUT),
      ..Default::default()
   }
}

fn shape() -> CommandShape {
   CommandShape::Subcommands(vec![
      Branch::Subcommand(Subcommand {
         name:        "encode".to_owned(),
         description: "Turns text into Base64, hex, binary and other formats".to_owned(),
         options:     vec![text_option("The text to encode"), format_option(false, true)],
      }),
      Branch::Subcommand(Subcommand {
         name:        "decode".to_owned(),
         description: "Turns Base64, hex, binary and other formats back into text".to_owned(),
         options:     vec![text_option("The text to decode"), format_option(true, false)],
      }),
   ])
}

fn run_decode(text: &str, picked: &str) -> Outcome {
   if picked == "auto" {
      return match detect(text) {
         Some((format, plain)) => deliver(&format!("Decoded from {}", label_of(format)), &plain),
         None => {
            toast("Couldn't tell how this is encoded. Pick the format yourself");
            Outcome::None
         },
      };
   }
   let Some((format, ..)) = FORMATS.iter().find(|(_, value, _)| *value == picked) else {
      toast("Pick a format from the list");
      return Outcome::None;
   };
   match decode(text, *format) {
      Ok(plain) => deliver(&format!("Decoded from {}", label_of(*format)), &plain),
      Err("binary") => {
         toast("That decodes to data that isn't readable text");
         Outcome::None
      },
      Err("one-way") => {
         toast("A fingerprint can't be turned back into text");
         Outcome::None
      },
      Err(_) => {
         toast(&format!("That isn't valid {}", label_of(*format)));
         Outcome::None
      },
   }
}

struct TextEncoder;

#[velacord_sdk::plugin(
   grants: [],
   description: "Encodes and decodes text as Base64, hex, binary, link encoding, ROT13 and more with /codec, and copies the result",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for TextEncoder {
   async fn init() -> Result<(), String> {
      let command = declare_command(0, "codec", "Encode or decode text", None, &shape())
         .map_err(|err| format!("no /codec: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn invoked(_tag: u32, invocation: Invocation, _place: Place) -> Outcome {
      let Some(text) = text_of(&invocation, "text").filter(|text| !text.is_empty()) else {
         toast("Type the text first");
         return Outcome::None;
      };
      let picked = text_of(&invocation, "format").unwrap_or_else(|| "auto".to_owned());
      match invocation.path.last().map(String::as_str) {
         Some("encode") => {
            match FORMATS.iter().find(|(_, value, _)| *value == picked) {
               Some((format, _, label)) => deliver(&format!("Encoded as {label}"), &encode(&text, *format)),
               None => {
                  toast("Pick a format from the list");
                  Outcome::None
               },
            }
         },
         Some("decode") => run_decode(&text, &picked),
         _ => {
            toast("Pick encode or decode");
            Outcome::None
         },
      }
   }
}
