mod kit;
mod sha256;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   entities::Message,
   host::sleep,
   http::{
      FetchError,
      Method,
      Request,
      fetch,
   },
   log::{
      Level,
      write,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      ButtonStyle,
      Choice,
      Dialog,
      DialogSize,
      MessageAction,
      Mounted,
      Node,
      Space,
      TextStyle,
      add_message_action,
      choose,
      copy,
      open_dialog,
      open_url,
      toast,
   },
};

use crate::sha256::Sha256;

const ROW: u32 = 1;
const CLOSE: u32 = 2;
const COPY_HASH: u32 = 3;
const LOOK_UP: u32 = 4;
const MOST_BYTES: u64 = 50 * 1024 * 1024;
const SLICE: usize = 2 * 1024 * 1024;

struct Candidate {
   name: String,
   url:  String,
   size: Option<u64>,
}

struct Shown {
   _mounted: Mounted,
   _nodes:   Vec<Node>,
   hash:     String,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

fn readable_size(bytes: u64) -> String {
   const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
   if bytes < 1024 {
      return if bytes == 1 { "1 byte".to_owned() } else { format!("{bytes} bytes") };
   }
   let mut amount = bytes as f64 / 1024.0;
   let mut unit = 0;
   while amount >= 1024.0 && unit + 1 < UNITS.len() {
      amount /= 1024.0;
      unit += 1;
   }
   format!("{amount:.1} {}", UNITS[unit])
}

fn candidates(message: &Message) -> Vec<Candidate> {
   let listed = message
      .json()
      .get("attachments")
      .map(|list| list.items())
      .unwrap_or_default();
   message
      .attachments()
      .iter()
      .enumerate()
      .filter_map(|(index, attachment)| {
         let url = attachment.url().or_else(|| attachment.proxy_url())?;
         let size = listed
            .iter()
            .find(|item| {
               let id = item.get("id").and_then(|id| id.unsigned().or_else(|| id.text()?.parse().ok()));
               id.is_some() && id == attachment.id()
            })
            .or_else(|| listed.get(index))
            .and_then(|item| item.get("size"))
            .and_then(|size| size.unsigned());
         Some(Candidate {
            name: attachment.filename().unwrap_or_else(|| "Unnamed file".to_owned()),
            url,
            size,
         })
      })
      .collect()
}

async fn pick(files: Vec<Candidate>) -> Option<Candidate> {
   if files.len() <= 1 {
      return files.into_iter().next();
   }
   let rows = files
      .iter()
      .map(|file| {
         Choice {
            label:  file.name.clone(),
            icon:   None,
            danger: false,
         }
      })
      .collect();
   let picked = choose(Some("Fingerprint which file?".to_owned()), None, rows).await?;
   files.into_iter().nth(usize::try_from(picked).ok()?)
}

async fn download(url: String) -> Result<Vec<u8>, &'static str> {
   let response = fetch(Request {
      method: Method::Get,
      url,
      headers: Vec::new(),
      body: None,
   })
   .await
   .map_err(|err| {
      match err {
         FetchError::TooLarge => "This file is too big to fingerprint (the limit is 50 MB)",
         FetchError::Timeout => "The download took too long. Try again in a moment",
         FetchError::BadUrl => "This file has no usable link",
         FetchError::Network(detail) => {
            write(Level::Warn, &format!("file-hash: download failed: {detail}"));
            "The file could not be downloaded"
         },
      }
   })?;
   match response.status {
      200..=299 => Ok(response.body),
      403 | 404 | 410 => Err("This file is no longer available"),
      status => {
         write(Level::Warn, &format!("file-hash: download answered {status}"));
         Err("The file could not be downloaded")
      },
   }
}

async fn fingerprint(bytes: &[u8]) -> String {
   let mut hasher = Sha256::default();
   for slice in bytes.chunks(SLICE) {
      hasher.update(slice);
      sleep(0).await;
   }
   sha256::hex(&hasher.finish())
}

fn show(name: &str, size: u64, hash: String) -> Option<()> {
   let root = kit::column(0, Space::Md)?;
   kit::add(&root, kit::text(name, TextStyle::Heading));
   kit::add(&root, kit::text(&format!("Size: {}", readable_size(size)), TextStyle::Muted));
   let card = kit::card(Some("SHA-256 fingerprint"), None)?;
   kit::add(&card, kit::text(&hash, TextStyle::Code));
   kit::add(
      &card,
      kit::text(
         "Identical files always have the same fingerprint, so you can compare it with the one the author published or look it up on VirusTotal.",
         TextStyle::Muted,
      ),
   );
   kit::add(&root, Some(card));
   kit::add(
      &root,
      kit::text(
         "Looking it up only sends this fingerprint to VirusTotal. The file itself is never uploaded.",
         TextStyle::Muted,
      ),
   );
   let footer = kit::row(0, Space::Sm)?;
   kit::add(&footer, kit::button(CLOSE, "Close", ButtonStyle::Secondary));
   kit::add(&footer, kit::button(COPY_HASH, "Copy SHA-256", ButtonStyle::Secondary));
   kit::add(&footer, kit::button(LOOK_UP, "Look up on VirusTotal", ButtonStyle::Primary));
   let mounted = open_dialog(
      &Dialog {
         title:    "File fingerprint".to_owned(),
         subtitle: None,
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )
   .inspect_err(|err| write(Level::Warn, &format!("file-hash: dialog: {}", err.name())))
   .ok()?;
   SHOWN.set(Some(Shown {
      _mounted: mounted,
      _nodes: vec![root, footer],
      hash,
   }));
   Some(())
}

async fn run(message: &Message) {
   let files = candidates(message);
   if files.is_empty() {
      toast("This message has no file to fingerprint");
      return;
   }
   let Some(file) = pick(files).await else {
      return;
   };
   if file.size.is_some_and(|size| size > MOST_BYTES) {
      toast("This file is too big to fingerprint (the limit is 50 MB)");
      return;
   }
   toast(&format!("Downloading {}", file.name));
   let bytes = match download(file.url).await {
      Ok(bytes) => bytes,
      Err(reason) => {
         toast(reason);
         return;
      },
   };
   if bytes.len() as u64 > MOST_BYTES {
      toast("This file is too big to fingerprint (the limit is 50 MB)");
      return;
   }
   let hash = fingerprint(&bytes).await;
   SHOWN.set(None);
   if show(&file.name, bytes.len() as u64, hash).is_none() {
      toast("The fingerprint could not be shown");
   }
}

struct FileHash;

#[velacord_sdk::plugin(
   grants: [http],
   description: "Adds a File fingerprint message action that shows a file's SHA-256 so you can compare it or look it up on VirusTotal without uploading the file",
   warning: "Only when you press Look up on VirusTotal, opens virustotal.com in your browser with the file's fingerprint. The file itself is never uploaded",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FileHash {
   async fn init() -> Result<(), String> {
      let action = add_message_action(ROW, &MessageAction {
         row:         Choice {
            label:  "File fingerprint".to_owned(),
            icon:   Some(Icon::Mana("PaperLock".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      !message.attachments().is_empty()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      if BUSY.replace(true) {
         toast("Still working on the last file. One moment");
         return;
      }
      run(message).await;
      BUSY.set(false);
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (CLOSE, Event::Press) | (_, Event::Dismissed) => SHOWN.set(None),
         (COPY_HASH, Event::Press) => {
            match SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.hash.clone())) {
               Some(hash) => {
                  copy(&hash);
                  toast("Fingerprint copied");
               },
               None => toast("The fingerprint is no longer open"),
            }
         },
         (LOOK_UP, Event::Press) => {
            let Some(hash) = SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.hash.clone()))
            else {
               toast("The fingerprint is no longer open");
               return;
            };
            match open_url(&format!("https://www.virustotal.com/gui/file/{hash}")) {
               Ok(()) => toast("Opening VirusTotal in your browser"),
               Err(err) => {
                  write(Level::Warn, &format!("file-hash: open: {}", err.name()));
                  toast("Your browser could not be opened");
               },
            }
         },
         _ => {},
      }
   }
}
