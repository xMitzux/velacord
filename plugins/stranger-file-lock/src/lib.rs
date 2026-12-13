mod cache;
mod friends;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      VecDeque,
   },
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   entities::Message,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   rewrite::{
      enqueue,
      intercept,
      set_raw_json,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      MessageAction,
      add_message_action,
      toast,
   },
};
use velacord_sdk::Event;

const MOST_KEPT: usize = 500;
const RISKY: &[&str] = &[
   "exe", "scr", "bat", "cmd", "com", "pif", "msi", "msix", "msp", "appx", "appxbundle", "vbs", "vbe", "js", "jse", "wsf", "wsh",
   "hta", "ps1", "psm1", "psd1", "jar", "apk", "xapk", "lnk", "url", "reg", "cpl", "dll", "sys", "iso", "img", "vhd", "vhdx",
   "xll", "docm", "xlsm", "pptm", "dotm", "xlam", "one", "chm", "scf", "inf", "msc", "gadget", "application", "appref-ms",
   "library-ms", "settingcontent-ms", "sh", "command", "app", "pkg", "dmg", "deb", "rpm", "elf", "bin", "run", "py", "pyw",
];
const ARCHIVES: &[&str] = &["zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "cab", "arj", "ace", "lzh"];

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Relations,
   Show,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "archives",
      title = "Also hold back archives",
      description = "Treat ZIP, RAR, 7z and other archives like programs, since they often carry them",
      default = false
   )]
   archives: bool,
   #[setting(
      key = "groups",
      title = "Also in group chats",
      description = "Hold back risky files from non-friends in group chats too",
      default = true
   )]
   groups:   bool,
}

#[derive(Default)]
struct State {
   originals: HashMap<u64, String>,
   order:     VecDeque<u64>,
   hooks:     Vec<Subscription>,
   actions:   Vec<Action>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn quote(text: &str) -> String {
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for letter in text.chars() {
      match letter {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         '\n' => out.push_str("\\n"),
         '\r' => out.push_str("\\r"),
         '\t' => out.push_str("\\t"),
         letter if (letter as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", letter as u32)),
         letter => out.push(letter),
      }
   }
   out.push('"');
   out
}

fn risky(name: &str, archives: bool) -> bool {
   let lower = name.trim().trim_end_matches(['.', ' ']).to_ascii_lowercase();
   let Some((_, ext)) = lower.rsplit_once('.') else {
      return false;
   };
   RISKY.contains(&ext) || (archives && ARCHIVES.contains(&ext))
}

fn plural(count: usize) -> String {
   if count == 1 { "1 file".to_owned() } else { format!("{count} files") }
}

fn held_back(json: &Value, options: &Options) -> Option<(u64, String)> {
   if json.get("guild_id").is_some_and(|guild| guild.kind() != JsonKind::Null) {
      return None;
   }
   if !options.groups && json.get("channel_type").and_then(|kind| kind.integer()) == Some(cache::GROUP_DM) {
      return None;
   }
   let author = json.get("author")?.get("id")?.unsigned()?;
   if Some(author) == current_user() || !friends::loaded() || friends::is_friend(author) {
      return None;
   }
   let id = json.get("id")?.unsigned()?;
   let original = json.to_text();
   let attachments = json.get("attachments")?.items();
   let (bad, kept): (Vec<_>, Vec<_>) = attachments.into_iter().partition(|file| {
      file.get("filename").and_then(|name| name.text()).is_some_and(|name| risky(&name, options.archives))
   });
   if bad.is_empty() {
      return None;
   }
   let names = bad
      .iter()
      .filter_map(|file| file.get("filename")?.text())
      .collect::<Vec<_>>()
      .join(", ");
   let kept = kept.iter().map(Value::to_text).collect::<Vec<_>>().join(",");
   if !json.set("attachments", &format!("[{kept}]")) {
      return None;
   }
   let content = json.get("content").and_then(|content| content.text()).unwrap_or_default();
   let note = format!(
      "-# {} held back because this person isn't your friend: {names}. Show {} from the message menu",
      plural(bad.len()),
      if bad.len() == 1 { "it" } else { "them" }
   );
   let fresh = if content.trim().is_empty() { note } else { format!("{content}\n{note}") };
   if !json.set("content", &quote(&fresh)) {
      return None;
   }
   Some((id, original))
}

fn remember(id: u64, original: String) {
   STATE.with_borrow_mut(|state| {
      if state.originals.insert(id, original).is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > MOST_KEPT {
         if let Some(old) = state.order.pop_front() {
            state.originals.remove(&old);
         }
      }
   });
}

struct StrangerFileLock;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [rewrite],
   settings: Options,
   description: "Holds back programs, scripts and disk images that people who aren't your friends send you in DMs, until you choose to show them",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerFileLock {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![intercept(Hook::Messages.into(), Event::MessageCreate.name(), all)?];
      for event in friends::EVENTS {
         match subscribe(Hook::Relations.into(), event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => write(Level::Info, &format!("stranger-file-lock: no {event} events: {}", err.name())),
         }
      }
      let action = add_message_action(Hook::Show.into(), &MessageAction {
         row:         Choice {
            label:  "Show held back files".to_owned(),
            icon:   Some(Icon::Mana("EyeSlash".to_owned())),
            danger: true,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })?;
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.actions = vec![action];
      });
      friends::load().await;
      Ok(())
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      let json = payload.json();
      let Some((id, original)) = held_back(&json, &Options::load()) else {
         return Verdict::Keep;
      };
      match set_raw_json(payload, &json.to_text()) {
         Ok(()) => remember(id, original),
         Err(err) => write(Level::Info, &format!("stranger-file-lock: {}", err.name())),
      }
      Verdict::Keep
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      if tag == Hook::Relations {
         friends::handle(&payload.event(), &payload.json());
      }
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      message.id().is_some_and(|id| STATE.with_borrow(|state| state.originals.contains_key(&id)))
   }

   async fn message_action(_tag: Hook, _child: Option<u32>, message: &Message) {
      let Some(id) = message.id() else {
         return;
      };
      let Some(original) = STATE.with_borrow(|state| state.originals.get(&id).cloned()) else {
         return;
      };
      match enqueue(Event::MessageUpdate.name(), &original) {
         Ok(()) => {
            STATE.with_borrow_mut(|state| state.originals.remove(&id));
            toast("The files are shown again. Only open them if you trust the sender");
         },
         Err(err) => {
            write(Level::Warn, &format!("stranger-file-lock: showing: {}", err.name()));
            toast("Couldn't show the files again");
         },
      }
   }
}
