use std::cell::RefCell;

use exports::velacord::plugin::messages_handler::Verdict;
use velacord::plugin::{
   messages::{
      SendHook,
      hook_send,
   },
   types::Place,
   ui::toast,
};

const CLEAN: &str = "https://discord.com/channels/";
const PREFIXES: [&str; 8] = [
   "https://canary.discord.com/channels/",
   "https://ptb.discord.com/channels/",
   "https://discordapp.com/channels/",
   "https://canary.discordapp.com/channels/",
   "https://ptb.discordapp.com/channels/",
   "https://www.discord.com/channels/",
   "https://www.discordapp.com/channels/",
   "http://discord.com/channels/",
];

thread_local! {
   static HOOK: RefCell<Option<SendHook>> = const { RefCell::new(None) };
}

fn matches_at(text: &str, at: usize, prefix: &str) -> bool {
   text.get(at..at + prefix.len())
      .is_some_and(|part| part.eq_ignore_ascii_case(prefix))
}

fn normalize(text: &str) -> Option<String> {
   let lower = text.to_ascii_lowercase();
   if !lower.contains("/channels/") {
      return None;
   }
   let mut out = String::with_capacity(text.len());
   let mut changed = false;
   let mut at = 0;
   'outer: while at < text.len() {
      for prefix in PREFIXES {
         if matches_at(text, at, prefix) {
            out.push_str(CLEAN);
            at += prefix.len();
            changed = true;
            continue 'outer;
         }
      }
      let Some(letter) = text[at..].chars().next() else {
         break;
      };
      out.push(letter);
      at += letter.len_utf8();
   }
   changed.then_some(out)
}

struct NormalizeMessageLinks;

#[velacord_sdk::plugin(
   grants: [messages],
   description: "Turns Canary, PTB and old discordapp.com message links you send into normal discord.com links",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NormalizeMessageLinks {
   async fn init() -> Result<(), String> {
      HOOK.set(Some(hook_send(0)));
      Ok(())
   }

   fn send(_tag: u32, text: String, _place: Place) -> Verdict {
      match normalize(&text) {
         Some(clean) => {
            toast("Message link cleaned");
            Verdict::Replace(clean)
         },
         None => Verdict::Keep,
      }
   }
}
