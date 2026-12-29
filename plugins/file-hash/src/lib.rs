mod sha256;
use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   app,
   build,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
   },
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
   web::{
      self,
      WebTrouble,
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
   _mounted: screen::Shown,
   _nodes:   Vec<Node>,
   hash:     String,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

fn readable_size(bytes: u64) -> String {
   const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
   if bytes < 1024 {
      return if bytes == 1 {
         "1 byte".to_owned()
      } else {
         format!("{bytes} bytes")
      };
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
   let listed = message.list("attachments");
   message
      .list("attachments")
      .iter()
      .enumerate()
      .filter_map(|(index, attachment)| {
         let url = attachment
            .text("url")
            .or_else(|| attachment.text("proxy_url"))?;
         let size = listed
            .iter()
            .find(|item| {
               let id = item
                  .at("id")
                  .and_then(|id| id.as_id().or_else(|| id.as_text()?.parse().ok()));
               id.is_some() && id == attachment.id("id")
            })
            .or_else(|| listed.get(index))
            .and_then(|item| item.at("size"))
            .and_then(|size| size.as_id());
         Some(Candidate {
            name: attachment
               .text("filename")
               .unwrap_or_else(|| "Unnamed file".to_owned()),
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
   let picked = screen::ask(Some("Fingerprint which file?".to_owned()), None, rows).await?;
   files.into_iter().nth(usize::try_from(picked).ok()?)
}

async fn download(url: String) -> Result<Vec<u8>, &'static str> {
   let response = web::fetch(web::Request {
      method: web::Method::Get,
      url,
      headers: Vec::new(),
      body: None,
   })
   .await
   .map_err(|err| {
      match err {
         WebTrouble::TooBig => "This file is too big to fingerprint (the limit is 50 MB)",
         WebTrouble::TooSlow => "The download took too long. Try again in a moment",
         WebTrouble::BadUrl => "This file has no usable link",
         WebTrouble::Broken(detail) => {
            app::warn(&format!("file-hash: download failed: {detail}"));
            "The file could not be downloaded"
         },
      }
   })?;
   match response.status {
      200..=299 => Ok(response.body),
      403 | 404 | 410 => Err("This file is no longer available"),
      status => {
         app::warn(&format!("file-hash: download answered {status}"));
         Err("The file could not be downloaded")
      },
   }
}

async fn fingerprint(bytes: &[u8]) -> String {
   let mut hasher = Sha256::default();
   for slice in bytes.chunks(SLICE) {
      hasher.update(slice);
      app::sleep(0).await;
   }
   sha256::hex(&hasher.finish())
}

fn show(name: &str, size: u64, hash: String) -> Option<()> {
   let root = build::column(0, Gap::Medium)?;
   build::add(&root, build::text(name, Lettering::Title));
   build::add(
      &root,
      build::text(&format!("Size: {}", readable_size(size)), Lettering::Quiet),
   );
   let card = build::card(Some("SHA-256 fingerprint"), None)?;
   build::add(&card, build::text(&hash, Lettering::Code));
   build::add(
      &card,
      build::text(
         "Identical files always have the same fingerprint, so you can compare it with the one the author published or look it up on VirusTotal.",
         Lettering::Quiet,
      ),
   );
   build::add(&root, Some(card));
   build::add(
      &root,
      build::text(
         "Looking it up only sends this fingerprint to VirusTotal. The file itself is never uploaded.",
         Lettering::Quiet,
      ),
   );
   let footer = build::row(0, Gap::Small)?;
   build::add(&footer, build::button(CLOSE, "Close", ButtonLook::Second));
   build::add(
      &footer,
      build::button(COPY_HASH, "Copy SHA-256", ButtonLook::Second),
   );
   build::add(
      &footer,
      build::button(LOOK_UP, "Look up on VirusTotal", ButtonLook::Main),
   );
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "File fingerprint".to_owned(),
         subtitle: None,
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )
   .inspect_err(|err| app::warn(&format!("file-hash: dialog: {}", err.name())))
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
      screen::toast("This message has no file to fingerprint");
      return;
   }
   let Some(file) = pick(files).await else {
      return;
   };
   if file.size.is_some_and(|size| size > MOST_BYTES) {
      screen::toast("This file is too big to fingerprint (the limit is 50 MB)");
      return;
   }
   screen::toast(&format!("Downloading {}", file.name));
   let bytes = match download(file.url).await {
      Ok(bytes) => bytes,
      Err(reason) => {
         screen::toast(reason);
         return;
      },
   };
   if bytes.len() as u64 > MOST_BYTES {
      screen::toast("This file is too big to fingerprint (the limit is 50 MB)");
      return;
   }
   let hash = fingerprint(&bytes).await;
   SHOWN.set(None);
   if show(&file.name, bytes.len() as u64, hash).is_none() {
      screen::toast("The fingerprint could not be shown");
   }
}

struct FileHash;

#[velacord_sdk::plugin(
   description: "Adds a File fingerprint message action that shows a file's SHA-256 so you can compare it or look it up on VirusTotal without uploading the file",
   warning: "Only when you press Look up on VirusTotal, opens virustotal.com in your browser with the file's fingerprint. The file itself is never uploaded",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FileHash {
   async fn start() -> Result<(), String> {
      let action = menus::add(ROW, Menu::Message, &Row {
         face:       Choice {
            label:  "File fingerprint".to_owned(),
            icon:   Some(Icon::Named("PaperLock".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      !message.list("attachments").is_empty()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      if BUSY.replace(true) {
         screen::toast("Still working on the last file. One moment");
         return;
      }
      run(message).await;
      BUSY.set(false);
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (CLOSE, Touch::Pressed) | (_, Touch::Closed) => SHOWN.set(None),
         (COPY_HASH, Touch::Pressed) => {
            match SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.hash.clone())) {
               Some(hash) => {
                  screen::copy(&hash);
                  screen::toast("Fingerprint copied");
               },
               None => screen::toast("The fingerprint is no longer open"),
            }
         },
         (LOOK_UP, Touch::Pressed) => {
            let Some(hash) =
               SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.hash.clone()))
            else {
               screen::toast("The fingerprint is no longer open");
               return;
            };
            match screen::open_link(&format!("https://www.virustotal.com/gui/file/{hash}")) {
               Ok(()) => screen::toast("Opening VirusTotal in your browser"),
               Err(err) => {
                  app::warn(&format!("file-hash: open: {}", err.name()));
                  screen::toast("Your browser could not be opened");
               },
            }
         },
         _ => {},
      }
   }
}
