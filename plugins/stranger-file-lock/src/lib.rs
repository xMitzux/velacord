mod friends;

use velacord_sdk::{
   Hold,
   Message,
   ToJson,
   Tree,
   app,
   data,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   menus,
   menus::{
      Menu,
      Row,
   },
   names,
   recent::Recent,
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

velacord_sdk::options! {
   archives = switch(off),
      "Also hold back archives",
      "Treat ZIP, RAR, 7z and other archives like programs, since they often carry them";

   groups = switch(on),
      "Also in group chats",
      "Hold back risky files from non-friends in group chats too";
}

velacord_sdk::memory! {
   ORIGINALS: Recent<String> = Recent::at_least(MOST_KEPT);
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
   if !options.groups && json.whole("channel_type") == Some(names::GROUP_CHAT) {
      return None;
   }
   let author = json.author()?;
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
   if !json.change("content", &fresh.to_json()) {
      return None;
   }
   Some((id, original))
}

struct StrangerFileLock;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Holds back programs, scripts and disk images that people who aren't your friends send you in DMs, until you choose to show them",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerFileLock {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen_first(Hook::Messages, Event::MessageCreate, all).hold()?;
      events::watch(friends::EVENTS.map(|event| (Hook::Relations, event)));
      menus::add(
         Hook::Show,
         Menu::Message,
         &Row::new("Show held back files", "EyeSlash")
            .risky()
            .asking(),
      )
      .hold()?;
      friends::load().await;
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      if let Some((id, original)) = held_back(payload, &Options::load()) {
         ORIGINALS.with_borrow_mut(|kept| kept.keep(id, original));
      }
      true
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::Relations {
         friends::handle(&payload.name, payload);
      }
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      message
         .id("id")
         .is_some_and(|id| ORIGINALS.with_borrow(|kept| kept.has(id)))
   }

   async fn message_chosen(_tag: Hook, _child: Option<u32>, message: &Message) {
      let Some(id) = message.id("id") else {
         return;
      };
      let Some(original) = ORIGINALS.with_borrow(|kept| kept.get(id).cloned()) else {
         return;
      };
      match events::feed(Event::MessageUpdate, &original) {
         Ok(()) => {
            ORIGINALS.with_borrow_mut(|kept| kept.forget(id));
            screen::toast("The files are shown again. Only open them if you trust the sender");
         },
         Err(err) => {
            app::warn(&format!("stranger-file-lock: showing: {}", err.name()));
            screen::toast("Couldn't show the files again");
         },
      }
   }

   async fn account(_user: u64) {
      friends::load().await;
   }
}
