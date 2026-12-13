use std::cell::RefCell;

use exports::velacord::plugin::composer_handler::PasteVerdict;
use velacord::plugin::{
   composer::{
      PasteHook,
      hook_paste,
   },
   log::{
      Level,
      write,
   },
   types::Place,
   ui::toast,
};

const BLACK_FLAG: char = '\u{1F3F4}';

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "direction",
      title = "Remove text direction tricks",
      description = "Hidden direction marks can make text look different from what it says",
      default = true
   )]
   direction: bool,
   #[setting(
      key = "trailing",
      title = "Trim spaces at line ends",
      description = "Also removes spaces and tabs left at the end of each line",
      default = false
   )]
   trailing:  bool,
   #[setting(
      key = "quiet",
      title = "Stay quiet",
      description = "Clean pasted text without showing a message",
      default = false
   )]
   quiet:     bool,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<PasteHook>> = const { RefCell::new(None) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

const fn invisible(letter: char) -> bool {
   matches!(letter, '\u{200B}' | '\u{2060}' | '\u{FEFF}' | '\u{180E}' | '\u{2061}'..='\u{2064}' | '\u{00AD}')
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
   Cleaned {
      text: out,
      removed,
   }
}

struct CleanPaste;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [messages],
   settings: Options,
   description: "Removes invisible characters from text you paste, which can carry hidden tracking marks or disguise what a text says",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CleanPaste {
   async fn init() -> Result<(), String> {
      match hook_paste(0) {
         Ok(hook) => HOOK.set(Some(hook)),
         Err(err) => write(Level::Info, &format!("clean-paste: no paste hook in this build: {}", err.name())),
      }
      Ok(())
   }

   fn composer_paste(_tag: u32, text: String, _place: Place) -> PasteVerdict {
      let options = options();
      let cleaned = clean(&text, &options);
      if cleaned.removed == 0 || cleaned.text == text {
         return PasteVerdict::Keep;
      }
      if cleaned.text.trim().is_empty() {
         if !options.quiet {
            toast("Nothing but hidden characters, so nothing was pasted");
         }
         return PasteVerdict::Drop;
      }
      if !options.quiet {
         let count = cleaned.removed;
         if count == 1 {
            toast("Removed 1 hidden character from what you pasted");
         } else {
            toast(&format!("Removed {count} hidden characters from what you pasted"));
         }
      }
      PasteVerdict::Replace(cleaned.text)
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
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
