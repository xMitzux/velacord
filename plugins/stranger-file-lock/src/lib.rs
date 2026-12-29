mod cache;
mod friends;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      VecDeque,
   },
};

use velacord_sdk::{
   Icon,
   Message,
   Tree,
   app,
   data,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen,
};

const MOST_KEPT: usize = 500;
const RISKY: &[&str] = &[
   "exe",
   "scr",
   "bat",
   "cmd",
   "com",
   "pif",
   "msi",
   "msix",
   "msp",
   "appx",
   "appxbundle",
   "vbs",
   "vbe",
   "js",
   "jse",
   "wsf",
   "wsh",
   "hta",
   "ps1",
   "psm1",
   "psd1",
   "jar",
   "apk",
   "xapk",
   "lnk",
   "url",
   "reg",
   "cpl",
   "dll",
   "sys",
   "iso",
   "img",
   "vhd",
   "vhdx",
   "xll",
   "docm",
   "xlsm",
   "pptm",
   "dotm",
   "xlam",
   "one",
   "chm",
   "scf",
   "inf",
   "msc",
   "gadget",
   "application",
   "appref-ms",
   "library-ms",
   "settingcontent-ms",
   "sh",
   "command",
   "app",
   "pkg",
   "dmg",
   "deb",
   "rpm",
   "elf",
   "bin",
   "run",
   "py",
   "pyw",
];
const ARCHIVES: &[&str] = &[
   "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "cab", "arj", "ace", "lzh",
];

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Relations,
   Show,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "archives",
      title = "Also hold back archives",
      about = "Treat ZIP, RAR, 7z and other archives like programs, since they often carry them",
      usual = false
   )]
   archives: bool,
   #[option(
      key = "groups",
      title = "Also in group chats",
      about = "Hold back risky files from non-friends in group chats too",
      usual = true
   )]
   groups:   bool,
}

#[derive(Default)]
struct State {
   originals: HashMap<u64, String>,
   order:     VecDeque<u64>,
   hooks:     Vec<Listener>,
   actions:   Vec<Entry>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn quote(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         b'\n' => "\\n".to_owned(),
         byte => format!("\\u{byte:04x}"),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn risky(name: &str, archives: bool) -> bool {
   let lower = name
      .trim()
      .trim_end_matches(['.', ' '])
      .to_ascii_lowercase();
   let Some((_, ext)) = lower.rsplit_once('.') else {
      return false;
   };
   RISKY.contains(&ext) || (archives && ARCHIVES.contains(&ext))
}

fn plural(count: usize) -> String {
   if count == 1 {
      "1 file".to_owned()
   } else {
      format!("{count} files")
   }
}

fn held_back(json: &Tree, options: &Options) -> Option<(u64, String)> {
   if json
      .at("guild_id")
      .is_some_and(|guild| guild.sort() != data::Kind::Nothing)
   {
      return None;
   }
   if !options.groups && json.whole("channel_type") == Some(cache::GROUP_DM) {
      return None;
   }
   let author = json.id("author/id")?;
   if Some(author) == app::me() || !friends::loaded() || friends::is_friend(author) {
      return None;
   }
   let id = json.id("id")?;
   let original = json.json(false);
   let attachments = json.at("attachments")?.items();
   let (bad, kept): (Vec<_>, Vec<_>) = attachments.into_iter().partition(|file| {
      file
         .text("filename")
         .is_some_and(|name| risky(&name, options.archives))
   });
   if bad.is_empty() {
      return None;
   }
   let names = bad
      .iter()
      .filter_map(|file| file.text("filename"))
      .collect::<Vec<_>>()
      .join(", ");
   let kept = kept
      .iter()
      .map(|it| it.json(false))
      .collect::<Vec<_>>()
      .join(",");
   if !json.change("attachments", &format!("[{kept}]")) {
      return None;
   }
   let content = json.text("content").unwrap_or_default();
   let note = format!(
      "-# {} held back because this person isn't your friend: {names}. Show {} from the message menu",
      plural(bad.len()),
      if bad.len() == 1 { "it" } else { "them" }
   );
   let fresh = if content.trim().is_empty() {
      note
   } else {
      format!("{content}\n{note}")
   };
   if !json.change("content", &quote(&fresh)) {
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
   options: Options,
   description: "Holds back programs, scripts and disk images that people who aren't your friends send you in DMs, until you choose to show them",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerFileLock {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = vec![events::listen_first(
         Hook::Messages,
         Event::MessageCreate,
         all,
      )?];
      for event in friends::EVENTS {
         match events::listen(Hook::Relations, event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => {
               app::note(&format!(
                  "stranger-file-lock: no {event} events: {}",
                  err.name()
               ))
            },
         }
      }
      let action = menus::add(Hook::Show, Menu::Message, &Row {
         face:       Choice {
            label:  "Show held back files".to_owned(),
            icon:   Some(Icon::Named("EyeSlash".to_owned())),
            danger: true,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })?;
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.actions = vec![action];
      });
      friends::load().await;
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      if let Some((id, original)) = held_back(payload, &Options::load()) {
         remember(id, original);
      }
      true
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::Relations {
         friends::handle(&payload.name.clone(), payload);
      }
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      message
         .id("id")
         .is_some_and(|id| STATE.with_borrow(|state| state.originals.contains_key(&id)))
   }

   async fn message_chosen(_tag: Hook, _child: Option<u32>, message: &Message) {
      let Some(id) = message.id("id") else {
         return;
      };
      let Some(original) = STATE.with_borrow(|state| state.originals.get(&id).cloned()) else {
         return;
      };
      match events::feed(Event::MessageUpdate, &original) {
         Ok(()) => {
            STATE.with_borrow_mut(|state| state.originals.remove(&id));
            screen::toast("The files are shown again. Only open them if you trust the sender");
         },
         Err(err) => {
            app::warn(&format!("stranger-file-lock: showing: {}", err.name()));
            screen::toast("Couldn't show the files again");
         },
      }
   }
}
