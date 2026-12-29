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

const CONFIRM_MS: u64 = 60_000;
const RESTORE: u32 = 1;
const RESTORE_DELAY_MS: u32 = 300;
const ROOTS: &[&str] = &["users\\", "users/", "documents and settings\\", "home/"];
const SHARED: &[&str] = &[
   "public",
   "default",
   "default user",
   "all users",
   "administrator",
   "user",
   "username",
   "you",
   "me",
   "name",
   "yourname",
   "your name",
   "runneradmin",
   "shared",
   "guest",
   "<user>",
   "%username%",
   "$user",
   "...",
];

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Mode {
   #[offer(value = "replace", label = "Swap the name for a placeholder")]
   Replace,
   #[offer(value = "hold", label = "Hold the message back and ask")]
   Hold,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "mode",
      title = "When a path shows your name",
      about = "Swap the name right away, or hold the message back so you can decide",
      usual = Mode::Replace
   )]
   mode:        Mode,
   #[option(
      key = "placeholder",
      title = "Placeholder",
      about = "What goes in place of the name in a path",
      usual = "user"
   )]
   placeholder: String,
   #[option(
      key = "extra",
      title = "Other names to hide",
      about = "More names that show up in your paths or logs, like your PC name, separated by commas",
      usual = ""
   )]
   extra:       String,
}

struct Held {
   text:    String,
   channel: Option<u64>,
   at:      u64,
}

thread_local! {
   static HOOK: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
   static RESTORING: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn name_end(text: &str, from: usize) -> usize {
   let found = text[from..].char_indices().find(|(_, letter)| {
      matches!(
         letter,
         '\\' | '/' | '"' | '\'' | '`' | '\n' | '\r' | '\t' | ')' | ']' | '>' | ',' | ';' | '|'
      )
   });
   match found {
      Some((at, '\\' | '/')) if !text[from..from + at].contains(':') => from + at,
      other => {
         let stop = other.map_or(text.len(), |(at, _)| from + at);
         text[from..stop]
            .find(char::is_whitespace)
            .map_or(stop, |space| from + space)
      },
   }
}

fn inside_link(lower: &str, at: usize) -> bool {
   let token_start = lower[..at]
      .rfind(char::is_whitespace)
      .map_or(0, |space| space + 1);
   lower[token_start..at].contains("://") || lower[token_start..at].contains("www.")
}

fn names_in(text: &str) -> Vec<(usize, usize)> {
   let lower = text.to_ascii_lowercase();
   let mut found = Vec::new();
   for root in ROOTS {
      let mut from = 0;
      while let Some(at) = lower[from..].find(root) {
         let start = from + at + root.len();
         from = start;
         let before = lower[..from - root.len()].chars().last();
         let rooted = match *root {
            "home/" => {
               before.is_none_or(|letter| letter == '/' || letter == '~' || letter.is_whitespace())
            },
            _ => before.is_some_and(|letter| letter == '\\' || letter == '/' || letter == ':'),
         };
         if !rooted || inside_link(&lower, start) {
            continue;
         }
         let end = name_end(text, start);
         let name = text[start..end].trim();
         if name.is_empty() || name.len() > 64 {
            continue;
         }
         if SHARED.contains(&name.to_lowercase().as_str()) {
            continue;
         }
         found.push((start, end));
      }
   }
   found.sort_unstable();
   found.dedup();
   found
}

fn extra_names(extra: &str) -> Vec<String> {
   extra
      .split(',')
      .map(|name| name.trim().to_owned())
      .filter(|name| name.chars().count() >= 3)
      .collect()
}

fn cleaned(text: &str, placeholder: &str, extra: &[String]) -> Option<String> {
   let spans = names_in(text);
   let mut out = String::with_capacity(text.len());
   let mut last = 0;
   for (start, end) in &spans {
      out.push_str(&text[last..*start]);
      out.push_str(placeholder);
      last = *end;
   }
   out.push_str(&text[last..]);
   let mut changed = !spans.is_empty();
   for name in extra {
      let lower = out.to_ascii_lowercase();
      let wanted = name.to_ascii_lowercase();
      if !lower.contains(&wanted) {
         continue;
      }
      let mut fresh = String::with_capacity(out.len());
      let mut from = 0;
      while let Some(at) = lower[from..].find(&wanted) {
         fresh.push_str(&out[from..from + at]);
         fresh.push_str(placeholder);
         from += at + wanted.len();
      }
      fresh.push_str(&out[from..]);
      out = fresh;
      changed = true;
   }
   changed.then_some(out)
}

fn confirmed(text: &str, channel: Option<u64>) -> bool {
   HELD.with_borrow_mut(|held| {
      let again = held.as_ref().is_some_and(|held| {
         held.text == text
            && held.channel == channel
            && app::clock().saturating_sub(held.at) < CONFIRM_MS
      });
      if again {
         *held = None;
      }
      again
   })
}

struct PathLeakGuard;

#[velacord_sdk::plugin(
   options: Options,
   description: "Hides your computer user name in file paths you paste into chat, like C:\\Users\\yourname\\ in an error log",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for PathLeakGuard {
   async fn start() -> Result<(), String> {
      HOOK.set(Some(typing::follow(0u32, Moment::Send)?));
      Ok(())
   }

   fn before_send(_tag: u32, text: String, place: Spot) -> Verdict {
      if confirmed(&text, place.channel) {
         return Verdict::Keep;
      }
      let options = Options::load();
      let placeholder = if options.placeholder.trim().is_empty() {
         "user".to_owned()
      } else {
         options.placeholder.trim().to_owned()
      };
      let Some(clean) = cleaned(&text, &placeholder, &extra_names(&options.extra)) else {
         return Verdict::Keep;
      };
      match options.mode {
         Mode::Replace => {
            screen::toast("Your user name was taken out of the paths in this message");
            Verdict::Swap(clean)
         },
         Mode::Hold => {
            HELD.set(Some(Held {
               text:    text.clone(),
               channel: place.channel,
               at:      app::clock(),
            }));
            RESTORING.set(Some(text));
            app::later(RESTORE, 0);
            screen::toast(
               "Not sent yet: a file path shows your user name. Press Enter again to send it anyway",
            );
            Verdict::Drop
         },
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag != RESTORE {
         return;
      }
      app::sleep(RESTORE_DELAY_MS).await;
      let Some(text) = RESTORING.take() else {
         return;
      };
      if let Err(err) = screen::write(&text) {
         app::warn(&format!(
            "path-leak-guard: putting the text back: {}",
            err.name()
         ));
         screen::toast("Your message was held back. Type it again to send it anyway");
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn swaps_user_names() {
      let text = "Error at C:\\Users\\Max\\AppData\\x.dll and /home/max/.config";
      assert_eq!(
         cleaned(text, "user", &[]).as_deref(),
         Some("Error at C:\\Users\\user\\AppData\\x.dll and /home/user/.config")
      );
      assert_eq!(cleaned("C:\\Users\\Public\\x", "user", &[]), None);
      assert_eq!(cleaned("we have users/ online", "user", &[]), None);
      assert_eq!(
         cleaned(
            "pc DESKTOP-ABC1 crashed",
            "pc",
            &["desktop-abc1".to_owned()]
         )
         .as_deref(),
         Some("pc pc crashed")
      );
   }
}
