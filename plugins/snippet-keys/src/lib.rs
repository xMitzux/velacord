use std::cell::{
   Cell as Flag,
   RefCell,
};

use exports::velacord::plugin::composer_handler::KeyVerdict;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   composer::{
      KeyHook,
      Keystroke,
      hook_keys,
      insert,
   },
   host::{
      defer,
      now,
      sleep,
   },
   log::{
      Level,
      write,
   },
   types::Place,
   ui::toast,
};

const INSERT: u32 = 1;
const INSERT_DELAY_MS: u32 = 40;
const ARMED_FOR_MS: u64 = 15_000;
const MOST_NAME_CHARS: usize = 32;

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Trigger {
   #[default]
   #[choice(value = "ctrl-space", label = "Ctrl+Space")]
   CtrlSpace,
   #[choice(value = "ctrl-shift-space", label = "Ctrl+Shift+Space")]
   CtrlShiftSpace,
   #[choice(value = "alt-space", label = "Alt+Space")]
   AltSpace,
}

impl Trigger {
   fn pressed(self, key: &Keystroke) -> bool {
      if key.key != "space" {
         return false;
      }
      match self {
         Self::CtrlSpace => key.ctrl && !key.shift && !key.alt,
         Self::CtrlShiftSpace => key.ctrl && key.shift && !key.alt,
         Self::AltSpace => key.alt && !key.ctrl && !key.shift,
      }
   }

   const fn label(self) -> &'static str {
      match self {
         Self::CtrlSpace => "Ctrl+Space",
         Self::CtrlShiftSpace => "Ctrl+Shift+Space",
         Self::AltSpace => "Alt+Space",
      }
   }
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "snippets",
      title = "Snippets",
      description = "One per line as name = text. Write \\n for a line break, like: sig = Best wishes,\\nAlex",
      default = "",
      multiline
   )]
   snippets: String,
   #[setting(
      key = "trigger",
      title = "Snippet key",
      description = "Press it in the message box, type a snippet name, then Enter, Tab or Space",
      default = Trigger::CtrlSpace
   )]
   trigger:  Trigger,
}

#[derive(Clone)]
struct Snippet {
   name: String,
   text: String,
}

#[derive(Default)]
struct Armed {
   since: u64,
   typed: String,
}

thread_local! {
   static OPTIONS: RefCell<Option<(Trigger, Vec<Snippet>)>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<KeyHook>> = const { RefCell::new(None) };
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static ARMED: RefCell<Option<Armed>> = const { RefCell::new(None) };
   static PENDING: RefCell<Option<String>> = const { RefCell::new(None) };
   static WARNED: Flag<bool> = const { Flag::new(false) };
}

fn parse(list: &str) -> Vec<Snippet> {
   list
      .lines()
      .filter_map(|line| {
         let (name, text) = line.split_once('=')?;
         let name = name.trim().to_lowercase();
         let text = text.trim().replace("\\n", "\n");
         (!name.is_empty() && !name.contains(char::is_whitespace) && !text.is_empty()).then_some(Snippet {
            name,
            text,
         })
      })
      .collect()
}

fn cached() -> (Trigger, Vec<Snippet>) {
   OPTIONS.with_borrow_mut(|cached| {
      cached
         .get_or_insert_with(|| {
            let options = Options::load();
            (options.trigger, parse(&options.snippets))
         })
         .clone()
   })
}

fn find(snippets: &[Snippet], typed: &str) -> Option<Snippet> {
   let typed = typed.to_lowercase();
   snippets
      .iter()
      .find(|snippet| snippet.name == typed)
      .or_else(|| {
         let mut starting = snippets.iter().filter(|snippet| snippet.name.starts_with(&typed));
         match (starting.next(), starting.next()) {
            (Some(only), None) => Some(only),
            _ => None,
         }
      })
      .cloned()
}

fn finish(typed: &str) {
   ARMED.set(None);
   if typed.is_empty() {
      toast("Snippet cancelled");
      return;
   }
   let (_, snippets) = cached();
   match find(&snippets, typed) {
      Some(snippet) => {
         PENDING.set(Some(snippet.text));
         defer(INSERT, 0);
      },
      None => toast(&format!("No snippet called {typed}")),
   }
}

fn armed_key(key: &Keystroke) -> KeyVerdict {
   let typed = ARMED.with_borrow(|armed| armed.as_ref().map(|armed| armed.typed.clone())).unwrap_or_default();
   if key.ctrl || key.alt {
      ARMED.set(None);
      return KeyVerdict::Keep;
   }
   match key.key.as_str() {
      "escape" => {
         ARMED.set(None);
         toast("Snippet cancelled");
         KeyVerdict::Drop
      },
      "enter" | "tab" | "space" => {
         finish(&typed);
         KeyVerdict::Drop
      },
      "backspace" => {
         ARMED.with_borrow_mut(|armed| {
            if let Some(armed) = armed.as_mut() {
               armed.typed.pop();
            }
         });
         KeyVerdict::Drop
      },
      _ => {
         let Some(text) = key.text.as_deref().filter(|text| !text.chars().any(char::is_control)) else {
            ARMED.set(None);
            return KeyVerdict::Keep;
         };
         ARMED.with_borrow_mut(|armed| {
            if let Some(armed) = armed.as_mut()
               && armed.typed.chars().count() < MOST_NAME_CHARS
            {
               armed.typed.push_str(text);
            }
         });
         KeyVerdict::Drop
      },
   }
}

fn listing() -> String {
   let (trigger, snippets) = cached();
   if snippets.is_empty() {
      return "You have no snippets yet. Add them in the Snippet Keys settings, one per line as name = text".to_owned();
   }
   let names = snippets
      .iter()
      .map(|snippet| snippet.name.as_str())
      .collect::<Vec<_>>()
      .join(", ");
   format!("Press {} in the message box, then type a name: {names}", trigger.label())
}

struct SnippetKeys;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [messages],
   settings: Options,
   description: "Press a key in the message box and type a short name to insert a saved text snippet",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SnippetKeys {
   async fn init() -> Result<(), String> {
      match hook_keys(0) {
         Ok(hook) => HOOK.set(Some(hook)),
         Err(err) => {
            write(Level::Info, &format!("snippet-keys: no key hook in this build: {}", err.name()));
         },
      }
      match register(0, "snippets", "List your text snippets", None) {
         Ok(command) => COMMAND.set(Some(command)),
         Err(err) => write(Level::Info, &format!("snippet-keys: no command: {}", err.name())),
      }
      Ok(())
   }

   fn composer_key(_tag: u32, key: Keystroke, _place: Place) -> KeyVerdict {
      let at = now();
      let armed = ARMED.with_borrow(|armed| armed.as_ref().map(|armed| armed.since));
      if let Some(since) = armed {
         if at.saturating_sub(since) <= ARMED_FOR_MS {
            return armed_key(&key);
         }
         ARMED.set(None);
      }
      let (trigger, snippets) = cached();
      if !trigger.pressed(&key) {
         return KeyVerdict::Keep;
      }
      if snippets.is_empty() {
         toast("Add snippets in the Snippet Keys settings first");
         return KeyVerdict::Drop;
      }
      ARMED.set(Some(Armed {
         since: at,
         typed: String::new(),
      }));
      toast("Snippet: type its name, then press Enter");
      KeyVerdict::Drop
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag != INSERT {
         return;
      }
      sleep(INSERT_DELAY_MS).await;
      let Some(text) = PENDING.take() else {
         return;
      };
      if let Err(err) = insert(&text) {
         write(Level::Warn, &format!("snippet-keys: insert: {}", err.name()));
         if !WARNED.replace(true) {
            toast("Couldn't put the snippet into the message box");
         }
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      Outcome::Reply(listing())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some((options.trigger, parse(&options.snippets))));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn reads_snippets_and_line_breaks() {
      let list = parse("sig = Best wishes,\\nAlex\nbad line\n = empty\nAddr=Main street 1");
      assert_eq!(list.len(), 2);
      assert_eq!(list[0].text, "Best wishes,\nAlex");
      assert_eq!(list[1].name, "addr");
   }

   #[test]
   fn finds_by_unique_start() {
      let list = parse("signature = a\naddress = b\naddon = c");
      assert_eq!(find(&list, "sig").map(|found| found.text), Some("a".to_owned()));
      assert!(find(&list, "ad").is_none());
      assert_eq!(find(&list, "ADDRESS").map(|found| found.text), Some("b".to_owned()));
   }
}
