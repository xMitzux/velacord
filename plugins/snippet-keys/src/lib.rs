use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord_sdk::{
   Spot,
   Verdict,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   screen,
   typing::{
      self,
      Moment,
      Stroke,
   },
};

const INSERT: u32 = 1;
const INSERT_DELAY_MS: u32 = 40;
const ARMED_FOR_MS: u64 = 15_000;
const MOST_NAME_CHARS: usize = 32;

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Offers)]
enum Trigger {
   #[default]
   #[offer(value = "ctrl-space", label = "Ctrl+Space")]
   CtrlSpace,
   #[offer(value = "ctrl-shift-space", label = "Ctrl+Shift+Space")]
   CtrlShiftSpace,
   #[offer(value = "alt-space", label = "Alt+Space")]
   AltSpace,
}

impl Trigger {
   fn pressed(self, key: &Stroke) -> bool {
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

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "snippets",
      title = "Snippets",
      about = "One per line as name = text. Write \\n for a line break, like: sig = Best wishes,\\nAlex",
      usual = "",
      lines
   )]
   snippets: String,
   #[option(
      key = "trigger",
      title = "Snippet key",
      about = "Press it in the message box, type a snippet name, then Enter, Tab or Space",
      usual = Trigger::CtrlSpace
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
   static HOOK: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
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
         (!name.is_empty() && !name.contains(char::is_whitespace) && !text.is_empty())
            .then_some(Snippet { name, text })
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
         let mut starting = snippets
            .iter()
            .filter(|snippet| snippet.name.starts_with(&typed));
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
      screen::toast("Snippet cancelled");
      return;
   }
   let (_, snippets) = cached();
   match find(&snippets, typed) {
      Some(snippet) => {
         PENDING.set(Some(snippet.text));
         app::later(INSERT, 0);
      },
      None => screen::toast(&format!("No snippet called {typed}")),
   }
}

fn armed_key(key: &Stroke) -> Verdict {
   let typed = ARMED
      .with_borrow(|armed| armed.as_ref().map(|armed| armed.typed.clone()))
      .unwrap_or_default();
   if key.ctrl || key.alt {
      ARMED.set(None);
      return Verdict::Keep;
   }
   match key.key.as_str() {
      "escape" => {
         ARMED.set(None);
         screen::toast("Snippet cancelled");
         Verdict::Drop
      },
      "enter" | "tab" | "space" => {
         finish(&typed);
         Verdict::Drop
      },
      "backspace" => {
         ARMED.with_borrow_mut(|armed| {
            if let Some(armed) = armed.as_mut() {
               armed.typed.pop();
            }
         });
         Verdict::Drop
      },
      _ => {
         let Some(text) = key
            .text
            .as_deref()
            .filter(|text| !text.chars().any(char::is_control))
         else {
            ARMED.set(None);
            return Verdict::Keep;
         };
         ARMED.with_borrow_mut(|armed| {
            if let Some(armed) = armed.as_mut()
               && armed.typed.chars().count() < MOST_NAME_CHARS
            {
               armed.typed.push_str(text);
            }
         });
         Verdict::Drop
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
   format!(
      "Press {} in the message box, then type a name: {names}",
      trigger.label()
   )
}

struct SnippetKeys;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Press a key in the message box and type a short name to insert a saved text snippet",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SnippetKeys {
   async fn start() -> Result<(), String> {
      match typing::follow(0u32, Moment::Key) {
         Ok(hook) => HOOK.set(Some(hook)),
         Err(err) => {
            app::note(&format!(
               "snippet-keys: no key hook in this build: {}",
               err.name()
            ));
         },
      }
      match commands::add(
         0u32,
         "snippets",
         "List your text snippets",
         None,
         &Form::Words,
      ) {
         Ok(command) => COMMAND.set(Some(command)),
         Err(err) => app::note(&format!("snippet-keys: no command: {}", err.name())),
      }
      Ok(())
   }

   fn before_key(_tag: u32, key: Stroke, _place: Spot) -> Verdict {
      let at = app::clock();
      let armed = ARMED.with_borrow(|armed| armed.as_ref().map(|armed| armed.since));
      if let Some(since) = armed {
         if at.saturating_sub(since) <= ARMED_FOR_MS {
            return armed_key(&key);
         }
         ARMED.set(None);
      }
      let (trigger, snippets) = cached();
      if !trigger.pressed(&key) {
         return Verdict::Keep;
      }
      if snippets.is_empty() {
         screen::toast("Add snippets in the Snippet Keys settings first");
         return Verdict::Drop;
      }
      ARMED.set(Some(Armed {
         since: at,
         typed: String::new(),
      }));
      screen::toast("Snippet: type its name, then press Enter");
      Verdict::Drop
   }

   async fn later(tag: u32, _id: u64) {
      if tag != INSERT {
         return;
      }
      app::sleep(INSERT_DELAY_MS).await;
      let Some(text) = PENDING.take() else {
         return;
      };
      if let Err(err) = screen::write(&text) {
         app::warn(&format!("snippet-keys: insert: {}", err.name()));
         if !WARNED.replace(true) {
            screen::toast("Couldn't put the snippet into the message box");
         }
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      commands::Answer::Reply(listing())
   }

   async fn changed(_key: OptionsKey, options: Options) {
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
      assert_eq!(
         find(&list, "sig").map(|found| found.text),
         Some("a".to_owned())
      );
      assert!(find(&list, "ad").is_none());
      assert_eq!(
         find(&list, "ADDRESS").map(|found| found.text),
         Some("b".to_owned())
      );
   }
}
