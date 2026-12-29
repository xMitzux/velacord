mod words;

use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Verdict,
   app,
   commands::{
      self,
      Call,
      Command,
      Field,
      Form,
      Given,
      Takes,
   },
   screen,
   typing::{
      self,
      Moment,
   },
};

use crate::words::{
   Dice,
   map_words,
};

const LONGEST_INPUT: usize = 1500;
const LONGEST_MESSAGE: usize = 2000;
const FACES: [&str; 12] = [
   "owo",
   "uwu",
   ">w<",
   "^w^",
   "(・`ω´・)",
   "(˘ω˘)",
   "nya~",
   ":3",
   "x3",
   "(◕ᴗ◕✿)",
   "( ˘ ³˘)♥",
   "ʕ•ᴥ•ʔ",
];

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "everything",
      title = "Uwuify everything you send",
      about = "Rewrites every message you send. Links, mentions, emojis and code stay as they are",
      usual = false
   )]
   everything: bool,
   #[option(
      key = "faces",
      title = "Add cute faces",
      about = "Puts a face like owo or :3 at the end",
      usual = true
   )]
   faces:      bool,
   #[option(
      key = "stutter",
      title = "Stutter now and then",
      about = "Turns some words into h-hello",
      usual = true
   )]
   stutter:    bool,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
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
      if options.stutter
         && first.is_some_and(char::is_alphabetic)
         && soft.chars().count() > 2
         && dice.chance(7)
      {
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

fn text_of(invocation: &Call) -> Option<String> {
   invocation.given.iter().find_map(|argument| {
      match &argument.1 {
         Given::Text(text) if argument.0 == "text" => Some(text.clone()),
         _ => None,
      }
   })
}

struct Uwuify;

#[velacord_sdk::plugin(
   options: Options,
   description: "Turns text into cute uwu speak with /uwu, and can uwuify everything you send if you switch it on",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for Uwuify {
   async fn start() -> Result<(), String> {
      let shape = Form::Fields(vec![Field {
         name: "text".to_owned(),
         about: "The text to uwuify".to_owned(),
         takes: Takes::Text,
         needed: true,
         longest: Some(LONGEST_INPUT as u32),
         ..Default::default()
      }]);
      let command = commands::add(0u32, "uwu", "Turn text into uwu speak", None, &shape)
         .map_err(|err| format!("no /uwu: {err:?}"))?;
      COMMAND.set(Some(command));
      HOOK.set(Some(typing::follow(0u32, Moment::Send)?));
      Ok(())
   }

   async fn run(_tag: u32, invocation: Call) -> commands::Answer {
      let Some(text) = text_of(&invocation).filter(|text| !text.trim().is_empty()) else {
         screen::toast("Type the text you want to uwuify");
         return commands::Answer::Nothing;
      };
      let mut dice = Dice::new(app::clock());
      let result = uwuify(&text, &options(), &mut dice);
      if result.chars().count() > LONGEST_MESSAGE {
         screen::toast("That text gets too long for one message");
         return commands::Answer::Nothing;
      }
      match screen::write(&result) {
         Ok(()) => screen::toast("Uwuified text is in the message box"),
         Err(err) => {
            app::note(&format!("uwuify: insert: {}", err.name()));
            screen::copy(&result);
            screen::toast("Uwuified text copied");
         },
      }
      commands::Answer::Nothing
   }

   fn before_send(_tag: u32, text: String, _place: Spot) -> Verdict {
      let options = options();
      if !options.everything || text.trim().is_empty() || text.starts_with('/') {
         return Verdict::Keep;
      }
      let result = uwuify(&text, &options, &mut Dice::new(app::clock()));
      if result == text || result.chars().count() > LONGEST_MESSAGE {
         Verdict::Keep
      } else {
         Verdict::Swap(result)
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}
