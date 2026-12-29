use std::cell::RefCell;

use velacord_sdk::{
   app,
   commands::{
      self,
      Call,
      Command,
      Field,
      Form,
      Given,
      Hint,
      Takes,
   },
   screen,
};

const MOST_SUGGESTIONS: usize = 25;

const FACES: [(&str, &str); 72] = [
   ("happy", "(◕‿◕)"),
   ("happy", "(｡◕‿◕｡)"),
   ("happy", "(＾▽＾)"),
   ("happy", "ヽ(・∀・)ﾉ"),
   ("happy", "(≧◡≦)"),
   ("happy", "(✿◠‿◠)"),
   ("happy", "٩(◕‿◕)۶"),
   ("excited", "(ﾉ◕ヮ◕)ﾉ*:･ﾟ✧"),
   ("excited", "ヽ(°〇°)ﾉ"),
   ("excited", "＼(＾▽＾)／"),
   ("excited", "(☆▽☆)"),
   ("excited", "o(≧▽≦)o"),
   ("love", "(♡˙︶˙♡)"),
   ("love", "(´∀｀)♡"),
   ("love", "(｡♥‿♥｡)"),
   ("love", "♡(ӦｖӦ｡)"),
   ("love", "(づ￣ ³￣)づ"),
   ("love", "(˘³˘)♥"),
   ("hug", "(っ´▽`)っ"),
   ("hug", "(づ｡◕‿‿◕｡)づ"),
   ("hug", "⊂(・▽・⊂)"),
   ("hug", "(つ≧▽≦)つ"),
   ("sad", "(╥﹏╥)"),
   ("sad", "(｡•́︿•̀｡)"),
   ("sad", "(ಥ﹏ಥ)"),
   ("sad", "(｡╯︵╰｡)"),
   ("sad", "( ´•︵•` )"),
   ("sad", "(T_T)"),
   ("angry", "(╬ Ò﹏Ó)"),
   ("angry", "(ノಠ益ಠ)ノ"),
   ("angry", "(＃`Д´)"),
   ("angry", "ヽ(`⌒´メ)ノ"),
   ("angry", "(•̀ᴗ•́)و ̑̑"),
   ("annoyed", "(￢_￢)"),
   ("annoyed", "(¬_¬)"),
   ("annoyed", "(－‸ლ)"),
   ("annoyed", "(￣ヘ￣)"),
   ("confused", "(・_・ヾ"),
   ("confused", "(⊙_☉)"),
   ("confused", "(°ロ°) ?"),
   ("confused", "ლ(ಠ_ಠ ლ)"),
   ("surprised", "(⊙ω⊙)"),
   ("surprised", "Σ(°ロ°)"),
   ("surprised", "(°o°)"),
   ("surprised", "w(°ｏ°)w"),
   ("embarrassed", "(⁄ ⁄•⁄ω⁄•⁄ ⁄)"),
   ("embarrassed", "(*/ω＼)"),
   ("embarrassed", "(＾◡＾;)"),
   ("embarrassed", "(〃▽〃)"),
   ("sleepy", "(－_－) zzZ"),
   ("sleepy", "(∪｡∪)｡｡｡zzZ"),
   ("sleepy", "(ᴗ˳ᴗ)"),
   ("cat", "(=^･ω･^=)"),
   ("cat", "(^・ω・^ )"),
   ("cat", "ฅ^•ﻌ•^ฅ"),
   ("cat", "(=①ω①=)"),
   ("bear", "ʕ•ᴥ•ʔ"),
   ("bear", "ʕ ´•̥̥̥ ᴥ•̥̥̥`ʔ"),
   ("bear", "ʕ￫ᴥ￩ʔ"),
   ("dog", "▼・ᴥ・▼"),
   ("dog", "U・ᴥ・U"),
   ("bunny", "(\\(•ᴗ•)/)"),
   ("bunny", "／(･ × ･)＼"),
   ("wave", "(・ω・)ノ"),
   ("wave", "ヾ(＾∇＾)"),
   ("wave", "(*・ω・)ﾉ"),
   ("dance", "♪┏(・o･)┛♪"),
   ("dance", "ヾ(⌐■_■)ノ♪"),
   ("cool", "(⌐■_■)"),
   ("cool", "(•_•) ( •_•)>⌐■-■ (⌐■_■)"),
   ("flex", "ᕦ(ò_óˇ)ᕤ"),
   ("magic", "(ﾉ>ω<)ﾉ :｡･:*:･ﾟ’★,｡･:*:･ﾟ’☆"),
];

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn face_of(invocation: &Call) -> Option<String> {
   invocation.given.iter().find_map(|argument| {
      match &argument.1 {
         Given::Text(text) if argument.0 == "face" => Some(text.trim().to_owned()),
         _ => None,
      }
   })
}

fn matches(typed: &str) -> Vec<Hint> {
   let typed = typed.trim().to_lowercase();
   FACES
      .iter()
      .filter(|(mood, face)| typed.is_empty() || mood.contains(&typed) || face.contains(&typed))
      .take(MOST_SUGGESTIONS)
      .map(|(mood, face)| {
         Hint {
            label: format!("{face}  {mood}"),
            value: (*face).to_owned(),
         }
      })
      .collect()
}

fn escaped(face: &str) -> String {
   let mut out = String::with_capacity(face.len() + 4);
   for letter in face.chars() {
      if matches!(letter, '\\' | '*' | '_' | '~' | '`' | '|') {
         out.push('\\');
      }
      out.push(letter);
   }
   out
}

fn resolve(picked: &str) -> String {
   let lower = picked.to_lowercase();
   FACES
      .iter()
      .find(|(mood, _)| *mood == lower)
      .map_or_else(|| picked.to_owned(), |(_, face)| (*face).to_owned())
}

struct Kaomoji;

#[velacord_sdk::plugin(
   description: "Adds /kaomoji to pick from dozens of text faces like (◕‿◕) or ʕ•ᴥ•ʔ by mood, ready in the message box",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for Kaomoji {
   async fn start() -> Result<(), String> {
      let shape = Form::Fields(vec![Field {
         name: "face".to_owned(),
         about: "Type a mood like happy, love, sad, cat or bear and pick a face".to_owned(),
         takes: Takes::Text,
         needed: true,
         hints: true,
         ..Default::default()
      }]);
      let command = commands::add(
         0u32,
         "kaomoji",
         "Put a text face into the message box",
         None,
         &shape,
      )
      .map_err(|err| format!("no /kaomoji: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn hints(_tag: u32, _call: Call, _field: String, typed: String) -> Vec<Hint> {
      matches(&typed)
   }

   async fn run(_tag: u32, invocation: Call) -> commands::Answer {
      let Some(picked) = face_of(&invocation).filter(|face| !face.is_empty()) else {
         screen::toast("Pick a face from the list");
         return commands::Answer::Nothing;
      };
      let face = resolve(&picked);
      match screen::write(&format!("{} ", escaped(&face))) {
         Ok(()) => {},
         Err(err) => {
            app::note(&format!("kaomoji: insert: {}", err.name()));
            screen::copy(&face);
            screen::toast("Face copied");
         },
      }
      commands::Answer::Nothing
   }
}
