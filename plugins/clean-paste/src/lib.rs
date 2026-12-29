use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Verdict,
   app,
   screen,
   typing::{
      self,
      Moment,
   },
};

const BLACK_FLAG: char = '\u{1F3F4}';

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "direction",
      title = "Remove text direction tricks",
      about = "Hidden direction marks can make text look different from what it says",
      usual = true
   )]
   direction: bool,
   #[option(
      key = "trailing",
      title = "Trim spaces at line ends",
      about = "Also removes spaces and tabs left at the end of each line",
      usual = false
   )]
   trailing:  bool,
   #[option(
      key = "quiet",
      title = "Stay quiet",
      about = "Clean pasted text without showing a message",
      usual = false
   )]
   quiet:     bool,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

const fn invisible(letter: char) -> bool {
   matches!(
      letter,
      '\u{200B}' | '\u{2060}' | '\u{FEFF}' | '\u{180E}' | '\u{2061}'..='\u{2064}' | '\u{00AD}'
   )
}

const fn direction_trick(letter: char) -> bool {
   matches!(letter, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

const fn tag_letter(letter: char) -> bool {
   matches!(letter, '\u{E0000}'..='\u{E007F}')
}

struct Cleaned {
   text:    String,
   removed: usize,
}

fn clean(text: &str, options: &Options) -> Cleaned {
   let keep_tags = text.contains(BLACK_FLAG);
   let mut removed = 0;
   let mut out = String::with_capacity(text.len());
   for letter in text.chars() {
      let drop = invisible(letter)
         || (options.direction && direction_trick(letter))
         || (!keep_tags && tag_letter(letter));
      if drop {
         removed += 1;
      } else {
         out.push(letter);
      }
   }
   if options.trailing {
      let trimmed = out
         .split('\n')
         .map(|line| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            let kept = line.trim_end_matches([' ', '\t']);
            removed += line.len() - kept.len();
            kept
         })
         .collect::<Vec<_>>()
         .join("\n");
      out = trimmed;
   }
   Cleaned { text: out, removed }
}

struct CleanPaste;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Removes invisible characters from text you paste, which can carry hidden tracking marks or disguise what a text says",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CleanPaste {
   async fn start() -> Result<(), String> {
      match typing::follow(0u32, Moment::Paste) {
         Ok(hook) => HOOK.set(Some(hook)),
         Err(err) => {
            app::note(&format!(
               "clean-paste: no paste hook in this build: {}",
               err.name()
            ))
         },
      }
      Ok(())
   }

   fn before_paste(_tag: u32, text: String, _place: Spot) -> Verdict {
      let options = options();
      let cleaned = clean(&text, &options);
      if cleaned.removed == 0 || cleaned.text == text {
         return Verdict::Keep;
      }
      if cleaned.text.trim().is_empty() {
         if !options.quiet {
            screen::toast("Nothing but hidden characters, so nothing was pasted");
         }
         return Verdict::Drop;
      }
      if !options.quiet {
         let count = cleaned.removed;
         if count == 1 {
            screen::toast("Removed 1 hidden character from what you pasted");
         } else {
            screen::toast(&format!(
               "Removed {count} hidden characters from what you pasted"
            ));
         }
      }
      Verdict::Swap(cleaned.text)
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn defaults() -> Options {
      Options {
         direction: true,
         trailing:  false,
         quiet:     false,
      }
   }

   #[test]
   fn strips_zero_width_marks() {
      let cleaned = clean("he\u{200B}llo\u{FEFF}", &defaults());
      assert_eq!(cleaned.text, "hello");
      assert_eq!(cleaned.removed, 2);
   }

   #[test]
   fn keeps_emoji_joiners_and_flags() {
      let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
      assert_eq!(clean(family, &defaults()).removed, 0);
      let wales = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0077}\u{E006C}\u{E0073}\u{E007F}";
      assert_eq!(clean(wales, &defaults()).removed, 0);
   }

   #[test]
   fn removes_direction_overrides() {
      assert_eq!(clean("abc\u{202E}fed", &defaults()).text, "abcfed");
   }
}
