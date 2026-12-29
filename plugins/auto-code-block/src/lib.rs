use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Tree,
   Verdict,
   app,
   data,
   screen,
   typing::{
      self,
      Moment,
   },
};

const LEAST_LINES: usize = 3;
const MOST_CHARS: usize = 1900;

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "language",
      title = "Add the language",
      about = "Guess the language so Discord colors the code",
      usual = true
   )]
   language: bool,
   #[option(
      key = "quiet",
      title = "Stay quiet",
      about = "Wrap code without showing a message",
      usual = false
   )]
   quiet:    bool,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

const OPENERS: [&str; 34] = [
   "fn ",
   "pub fn ",
   "let ",
   "const ",
   "var ",
   "function ",
   "def ",
   "class ",
   "import ",
   "from ",
   "#include",
   "using ",
   "namespace ",
   "public ",
   "private ",
   "protected ",
   "static ",
   "return ",
   "if (",
   "if(",
   "for (",
   "for(",
   "while (",
   "while(",
   "} else",
   "else {",
   "switch ",
   "impl ",
   "struct ",
   "enum ",
   "package ",
   "#!/",
   "SELECT ",
   "export ",
];

fn code_like(line: &str) -> bool {
   let trimmed = line.trim();
   if trimmed.is_empty() {
      return false;
   }
   if OPENERS.iter().any(|opener| trimmed.starts_with(opener)) {
      return true;
   }
   let ends = [";", "{", "}", "};", "})", ");", "),", "=>", "->", "]", "):"];
   if ends.iter().any(|end| trimmed.ends_with(end)) {
      return true;
   }
   let indented = line.starts_with("    ") || line.starts_with('\t');
   indented && trimmed.chars().any(|letter| "(){}[]=;<>".contains(letter))
}

fn looks_like_code(text: &str) -> bool {
   if text.contains("```") || text.len() > MOST_CHARS {
      return false;
   }
   let lines = text
      .lines()
      .filter(|line| !line.trim().is_empty())
      .collect::<Vec<_>>();
   if lines.len() < LEAST_LINES {
      return false;
   }
   if json_document(text) {
      return true;
   }
   let code = lines.iter().filter(|line| code_like(line)).count();
   let prose = lines
      .iter()
      .filter(|line| {
         let trimmed = line.trim();
         trimmed.ends_with(['.', '!', '?']) && trimmed.split_whitespace().count() > 6
      })
      .count();
   code * 10 >= lines.len() * 7 && code >= LEAST_LINES && prose * 5 < lines.len()
}

fn json_document(text: &str) -> bool {
   let trimmed = text.trim();
   (trimmed.starts_with('{') || trimmed.starts_with('['))
      && Tree::parse(trimmed)
         .is_some_and(|value| matches!(value.sort(), data::Kind::Object | data::Kind::List))
}

fn has_any(text: &str, words: &[&str]) -> bool {
   words.iter().any(|word| text.contains(word))
}

fn language(text: &str) -> &'static str {
   let trimmed = text.trim_start();
   if json_document(text) {
      return "json";
   }
   if trimmed.starts_with("<?php") {
      return "php";
   }
   if trimmed.starts_with('<') {
      return "html";
   }
   if trimmed.starts_with("#!/")
      && has_any(trimmed.lines().next().unwrap_or_default(), &["sh", "bash"])
   {
      return "bash";
   }
   if has_any(text, &[
      "fn ",
      "let mut ",
      "impl ",
      "pub struct ",
      "::new(",
      "-> Result",
   ]) {
      return "rust";
   }
   if has_any(text, &["def ", "elif ", "self.", "import numpy", "print("]) && !text.contains(';') {
      return "python";
   }
   if has_any(text, &["#include", "std::", "int main("]) {
      return "cpp";
   }
   if has_any(text, &[
      "public class ",
      "System.out.",
      "public static void",
   ]) {
      return "java";
   }
   if has_any(text, &["using System", "namespace ", "Console.Write"]) {
      return "cs";
   }
   if has_any(text, &[
      "interface ",
      ": string",
      ": number",
      "export type ",
   ]) && has_any(text, &["const ", "let ", "=>"])
   {
      return "ts";
   }
   if has_any(text, &[
      "function ",
      "const ",
      "=>",
      "console.log",
      "require(",
      "document.",
   ]) {
      return "js";
   }
   if has_any(text, &["SELECT ", "INSERT INTO", "CREATE TABLE", "UPDATE "]) {
      return "sql";
   }
   if has_any(text, &["local ", "end\n", "then\n"]) && !text.contains(';') {
      return "lua";
   }
   ""
}

fn wrapped(text: &str, with_language: bool) -> String {
   let body = text.trim_matches('\n').trim_end();
   let tag = if with_language { language(body) } else { "" };
   format!("```{tag}\n{body}\n```")
}

struct AutoCodeBlock;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Pastes code you copied as a code block with colors, so it keeps its shape in chat",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AutoCodeBlock {
   async fn start() -> Result<(), String> {
      match typing::follow(0u32, Moment::Paste) {
         Ok(hook) => HOOK.set(Some(hook)),
         Err(err) => {
            app::note(&format!(
               "auto-code-block: no paste hook in this build: {}",
               err.name()
            ))
         },
      }
      Ok(())
   }

   fn before_paste(_tag: u32, text: String, _place: Spot) -> Verdict {
      if !looks_like_code(&text) {
         return Verdict::Keep;
      }
      let options = options();
      if !options.quiet {
         screen::toast("Pasted as a code block");
      }
      Verdict::Swap(wrapped(&text, options.language))
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn spots_code() {
      let rust = "fn main() {\n    let x = 1;\n    println!(\"{x}\");\n}";
      assert!(looks_like_code(rust));
      assert_eq!(language(rust), "rust");
      let python = "def add(a, b):\n    total = a + b\n    return total\n";
      assert!(looks_like_code(python));
      assert_eq!(language(python), "python");
   }

   #[test]
   fn leaves_prose_alone() {
      let prose = "Hey, are you coming tonight?\nI think we meet at eight.\nBring snacks if you can, thanks a lot.";
      assert!(!looks_like_code(prose));
      assert!(!looks_like_code("short\ntext"));
      let list = "- milk\n- eggs\n- bread";
      assert!(!looks_like_code(list));
   }
}
