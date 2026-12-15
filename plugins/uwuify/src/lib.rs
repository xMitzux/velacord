mod words;

use std::cell::RefCell;

use exports::velacord::plugin::messages_handler::Verdict;
use velacord::plugin::{
   commands::{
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
   messages::{
      SendHook,
      hook_send,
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

const LONGEST_INPUT: usize = 1500;
const LONGEST_MESSAGE: usize = 2000;
const FACES: [&str; 12] = [
   "owo", "uwu", ">w<", "^w^", "(・`ω´・)", "(˘ω˘)", "nya~", ":3", "x3", "(◕ᴗ◕✿)", "( ˘ ³˘)♥", "ʕ•ᴥ•ʔ",
];

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "everything",
      title = "Uwuify everything you send",
      description = "Rewrites every message you send. Links, mentions, emojis and code stay as they are",
      default = false
   )]
   everything: bool,
   #[setting(
      key = "faces",
      title = "Add cute faces",
      description = "Puts a face like owo or :3 at the end",
      default = true
   )]
   faces:      bool,
   #[setting(
      key = "stutter",
      title = "Stutter now and then",
      description = "Turns some words into h-hello",
      default = true
   )]
   stutter:    bool,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<SendHook>> = const { RefCell::new(None) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

fn soften(word: &str) -> String {
   let letters: Vec<char> = word.chars().collect();
   let mut out = String::with_capacity(word.len() + 4);
   let mut index = 0;
   while index < letters.len() {
      let letter = letters[index];
      let next = letters.get(index + 1).copied();
      let lower_next = next.map(|next| next.to_ascii_lowercase());
      match letter {
         'r' | 'l' => out.push('w'),
         'R' | 'L' => out.push('W'),
         'n' | 'N' if matches!(lower_next, Some('a' | 'e' | 'i' | 'o' | 'u')) => {
            out.push(letter);
            out.push(if letter == 'N' { 'Y' } else { 'y' });
         },
         'o' if next == Some('v') && letters.get(index + 2) == Some(&'e') => {
            out.push_str("uv");
            index += 3;
            continue;
         },
         _ => out.push(letter),
      }
      index += 1;
   }
   out
}

fn uwuify(text: &str, options: &Options, dice: &mut Dice) -> String {
   let mut body = map_words(text, |word| {
      let soft = soften(word);
      let first = soft.chars().next();
      if options.stutter && first.is_some_and(char::is_alphabetic) && soft.chars().count() > 2 && dice.chance(7) {
         let first = first.unwrap_or('a');
         format!("{first}-{soft}")
      } else {
         soft
      }
   });
   if options.faces && !body.trim().is_empty() && !body.trim_end().ends_with("```") {
      let face = FACES[usize::try_from(dice.below(FACES.len() as u64)).unwrap_or(0)];
      body = format!("{} {face}", body.trim_end());
   }
   body
}

fn text_of(invocation: &Invocation) -> Option<String> {
   invocation.arguments.iter().find_map(|argument| {
      match &argument.value {
         OptionValue::Text(text) if argument.name == "text" => Some(text.clone()),
         _ => None,
      }
   })
}

struct Uwuify;

#[velacord_sdk::plugin(
   grants: [messages],
   settings: Options,
   description: "Turns text into cute uwu speak with /uwu, and can uwuify everything you send if you switch it on",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for Uwuify {
   async fn init() -> Result<(), String> {
      let shape = CommandShape::Options(vec![CommandOption {
         name: "text".to_owned(),
         description: "The text to uwuify".to_owned(),
         kind: OptionKind::Text,
         required: true,
         max_length: Some(LONGEST_INPUT as u32),
         ..Default::default()
      }]);
      let command = declare_command(0, "uwu", "Turn text into uwu speak", None, &shape)
         .map_err(|err| format!("no /uwu: {err:?}"))?;
      COMMAND.set(Some(command));
      HOOK.set(Some(hook_send(0)));
      Ok(())
   }

   async fn invoked(_tag: u32, invocation: Invocation, _place: Place) -> Outcome {
      let Some(text) = text_of(&invocation).filter(|text| !text.trim().is_empty()) else {
         toast("Type the text you want to uwuify");
         return Outcome::None;
      };
      let mut dice = Dice::new(now());
      let result = uwuify(&text, &options(), &mut dice);
      if result.chars().count() > LONGEST_MESSAGE {
         toast("That text gets too long for one message");
         return Outcome::None;
      }
      match insert_composer(&result) {
         Ok(()) => toast("Uwuified text is in the message box"),
         Err(err) => {
            write(Level::Info, &format!("uwuify: insert: {}", err.name()));
            copy(&result);
            toast("Uwuified text copied");
         },
      }
      Outcome::None
   }

   fn send(_tag: u32, text: String, _place: Place) -> Verdict {
      let options = options();
      if !options.everything || text.trim().is_empty() || text.starts_with('/') {
         return Verdict::Keep;
      }
      let result = uwuify(&text, &options, &mut Dice::new(now()));
      if result == text || result.chars().count() > LONGEST_MESSAGE {
         Verdict::Keep
      } else {
         Verdict::Replace(result)
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}
