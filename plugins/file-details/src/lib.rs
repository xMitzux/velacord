mod clock;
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
   Spot,
   Tree,
   app,
   build,
   data::{
      file_mark,
      mark,
   },
   marks::{
      self,
      Art,
      Drawing,
      Marker,
      Piece,
      Place,
      Symbol,
   },
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   past,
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
};

const ROW: u32 = 1;
const CLOSE: u32 = 2;
const COPY_LINK: u32 = 100;
const MOST_FILES: usize = 25;
const WARNING: u32 = 0xF2_3F_43;
const CAUTION: u32 = 0xF0_B2_32;
const NOTE: u32 = 3;
const OPAQUE: u32 = 0xFF00_0000;
const MAX_REMEMBERED: usize = 2000;
const ALERT_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M12 3l10 18H2zM11 9v6h2V9zm0 7.5v2h2v-2z"/></svg>"#;

const PICTURE_ENDINGS: [&str; 11] = [
   "png", "jpg", "jpeg", "gif", "webp", "bmp", "avif", "heic", "heif", "tif", "tiff",
];
const VIDEO_ENDINGS: [&str; 7] = ["mp4", "mov", "webm", "mkv", "avi", "m4v", "wmv"];
const SOUND_ENDINGS: [&str; 7] = ["mp3", "wav", "m4a", "flac", "aac", "opus", "wma"];
const DOCUMENT_ENDINGS: [&str; 16] = [
   "txt", "md", "csv", "json", "log", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt",
   "rtf", "xml", "html",
];
const ARCHIVE_ENDINGS: [&str; 7] = ["zip", "rar", "7z", "tar", "gz", "tgz", "xz"];
const PROGRAM_ENDINGS: [&str; 14] = [
   "exe", "msi", "scr", "com", "bat", "cmd", "ps1", "vbs", "js", "jar", "apk", "dll", "lnk", "hta",
];
const PROGRAM_TYPES: [&str; 12] = [
   "application/x-msdownload",
   "application/x-msdos-program",
   "application/x-dosexec",
   "application/vnd.microsoft.portable-executable",
   "application/x-executable",
   "application/x-msi",
   "application/x-ms-installer",
   "application/java-archive",
   "application/vnd.android.package-archive",
   "application/x-bat",
   "application/x-sh",
   "application/x-mach-binary",
];
const ARCHIVE_TYPES: [&str; 6] = [
   "application/zip",
   "application/x-zip-compressed",
   "application/x-rar-compressed",
   "application/vnd.rar",
   "application/x-7z-compressed",
   "application/gzip",
];
const DOCUMENT_TYPES: [&str; 8] = [
   "application/pdf",
   "application/json",
   "application/xml",
   "application/msword",
   "application/rtf",
   "application/vnd.ms-excel",
   "application/vnd.ms-powerpoint",
   "application/vnd.openxmlformats",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
   Picture,
   Video,
   Sound,
   Document,
   Archive,
   Program,
}

impl Family {
   const fn named(self) -> &'static str {
      match self {
         Self::Picture => "picture",
         Self::Video => "video",
         Self::Sound => "sound file",
         Self::Document => "document",
         Self::Archive => "archive",
         Self::Program => "program",
      }
   }

   const fn reported(self) -> &'static str {
      match self {
         Self::Picture => "a picture",
         Self::Video => "a video",
         Self::Sound => "a sound file",
         Self::Document => "a document",
         Self::Archive => "an archive",
         Self::Program => "a program",
      }
   }

   fn from_name(name: &str) -> Option<Self> {
      let ending = name.rsplit_once('.')?.1.to_ascii_lowercase();
      let ending = ending.as_str();
      [
         (&PICTURE_ENDINGS[..], Self::Picture),
         (&VIDEO_ENDINGS[..], Self::Video),
         (&SOUND_ENDINGS[..], Self::Sound),
         (&DOCUMENT_ENDINGS[..], Self::Document),
         (&ARCHIVE_ENDINGS[..], Self::Archive),
         (&PROGRAM_ENDINGS[..], Self::Program),
      ]
      .into_iter()
      .find_map(|(endings, family)| endings.contains(&ending).then_some(family))
   }

   fn from_type(kind: &str) -> Option<Self> {
      let kind = kind
         .split(';')
         .next()
         .unwrap_or_default()
         .trim()
         .to_ascii_lowercase();
      if kind.starts_with("image/") {
         return Some(Self::Picture);
      }
      if kind.starts_with("video/") {
         return Some(Self::Video);
      }
      if kind.starts_with("audio/") {
         return Some(Self::Sound);
      }
      if kind.starts_with("text/") {
         return Some(Self::Document);
      }
      let starts = |list: &[&str]| list.iter().any(|known| kind.starts_with(known));
      if starts(&PROGRAM_TYPES) {
         Some(Self::Program)
      } else if starts(&ARCHIVE_TYPES) {
         Some(Self::Archive)
      } else if starts(&DOCUMENT_TYPES) {
         Some(Self::Document)
      } else {
         None
      }
   }

   fn fits(self, other: Self) -> bool {
      self == other
         || matches!(
            (self, other),
            (Self::Video, Self::Sound) | (Self::Sound, Self::Video)
         )
   }
}

struct FileFacts {
   name:    String,
   url:     Option<String>,
   lines:   Vec<String>,
   expiry:  Option<(String, bool)>,
   warning: Option<String>,
   caution: Option<String>,
}

struct Shown {
   _mounted: screen::Shown,
   _nodes:   Vec<Node>,
   links:    Vec<Option<String>>,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static DECORATOR: RefCell<Option<Marker>> = const { RefCell::new(None) };
   static NOTES: RefCell<Notes> = RefCell::new(Notes::default());
}

#[derive(Default)]
struct Notes {
   found: HashMap<u64, Option<(String, u32)>>,
   order: VecDeque<u64>,
}

impl Notes {
   fn remember(&mut self, id: u64, note: Option<(String, u32)>) {
      if self.found.insert(id, note).is_none() {
         self.order.push_back(id);
      }
      while self.order.len() > MAX_REMEMBERED {
         if let Some(old) = self.order.pop_front() {
            self.found.remove(&old);
         }
      }
   }
}

fn snowflake_of(value: &Tree) -> Option<u64> {
   value.as_id().or_else(|| value.as_text()?.parse().ok())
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
   if amount >= 100.0 {
      format!("{amount:.0} {}", UNITS[unit])
   } else {
      format!("{amount:.1} {}", UNITS[unit])
   }
}

fn readable_length(seconds: f64) -> String {
   let whole = seconds.max(0.0).round() as u64;
   if whole >= 3600 {
      format!("{}:{:02}:{:02}", whole / 3600, whole / 60 % 60, whole % 60)
   } else {
      format!("{}:{:02}", whole / 60, whole % 60)
   }
}

fn hex_after(url: &str, key: &str) -> Option<u64> {
   let query = url.split_once('?')?.1;
   query.split('&').find_map(|pair| {
      let (name, value) = pair.split_once('=')?;
      (name == key)
         .then(|| u64::from_str_radix(value, 16).ok())
         .flatten()
   })
}

fn expiry_line(url: &str) -> Option<(String, bool)> {
   let until_ms = hex_after(url, "ex")?.checked_mul(1000)?;
   if until_ms <= app::clock() {
      Some(("Link has expired".to_owned(), true))
   } else {
      Some((format!("Link valid until {}", clock::full(until_ms)), false))
   }
}

fn json_for(all: &[Tree], id: Option<u64>, index: usize) -> Option<Tree> {
   if let Some(id) = id
      && let Some(found) = all
         .iter()
         .position(|item| item.at("id").as_ref().and_then(snowflake_of) == Some(id))
   {
      return all.get(found).and_then(|item| item.at(""));
   }
   all.get(index).and_then(|item| item.at(""))
}

fn gather(message: &Message) -> Vec<FileFacts> {
   let listed = message.list("attachments");
   let voice = message.marked(mark::VOICE_MESSAGE);
   message
      .list("attachments")
      .iter()
      .take(MOST_FILES)
      .enumerate()
      .map(|(index, attachment)| {
         let raw = json_for(&listed, attachment.id("id"), index);
         let field = |key: &str| raw.as_ref().and_then(|raw| raw.field(key));
         let name = attachment
            .text("filename")
            .or_else(|| field("filename").and_then(|value| value.as_text()))
            .unwrap_or_else(|| "Unnamed file".to_owned());
         let kind = attachment
            .text("content_type")
            .or_else(|| field("content_type").and_then(|value| value.as_text()));
         let url = attachment
            .text("url")
            .or_else(|| attachment.text("proxy_url"));
         let mut lines = Vec::new();
         lines.push(format!(
            "Type: {}",
            kind
               .clone()
               .unwrap_or_else(|| "Not reported by Discord".to_owned())
         ));
         if let Some(size) = field("size").and_then(|value| value.as_id()) {
            lines.push(format!("Size: {}", readable_size(size)));
         }
         let width = field("width").and_then(|value| value.as_id());
         let height = field("height").and_then(|value| value.as_id());
         if let (Some(width), Some(height)) = (width, height)
            && width > 0
            && height > 0
         {
            lines.push(format!("Dimensions: {width} × {height} pixels"));
         }
         if let Some(seconds) = field("duration_secs").and_then(|value| value.as_number()) {
            let label = if voice {
               "Voice message length"
            } else {
               "Length"
            };
            lines.push(format!("{label}: {}", readable_length(seconds)));
         }
         let flags = attachment.marks();
         let mut marks = Vec::new();
         if (flags & file_mark::SPOILER != 0) || name.starts_with("SPOILER_") {
            marks.push("spoiler");
         }
         if flags & file_mark::CLIP != 0 {
            marks.push("clip");
         }
         if flags & file_mark::ANIMATED != 0 {
            marks.push("animated");
         }
         if flags & file_mark::EXPLICIT != 0 {
            marks.push("explicit");
         }
         if flags & file_mark::REMIX != 0 {
            marks.push("remix");
         }
         if !marks.is_empty() {
            lines.push(format!("Marked as: {}", marks.join(", ")));
         }
         let by_name = Family::from_name(&name);
         let by_type = kind.as_deref().and_then(Family::from_type);
         let warning = match (by_name, by_type) {
            (Some(named), Some(reported)) if named != Family::Program && !named.fits(reported) => {
               Some(format!(
                  "The name says {}, but Discord reports {}",
                  named.named(),
                  reported.reported()
               ))
            },
            _ => None,
         };
         let caution = (warning.is_none()
            && (by_name == Some(Family::Program) || by_type == Some(Family::Program)))
         .then(|| "This is a program. Only run it if you trust the sender.".to_owned());
         FileFacts {
            expiry: url.as_deref().and_then(expiry_line),
            name,
            url,
            lines,
            warning,
            caution,
         }
      })
      .collect()
}

fn file_card(index: usize, facts: &FileFacts) -> Option<Node> {
   let accent = facts.warning.as_ref().map(|_| WARNING);
   let card = build::card(Some(facts.name.as_str()), accent)?;
   if let Some(warning) = &facts.warning {
      build::add(&card, build::colored(warning, Lettering::Label, WARNING));
   }
   if let Some(caution) = &facts.caution {
      build::add(&card, build::colored(caution, Lettering::Label, CAUTION));
   }
   for line in &facts.lines {
      build::add(&card, build::text(line, Lettering::Normal));
   }
   if let Some((line, expired)) = &facts.expiry {
      let style = if *expired {
         Lettering::Label
      } else {
         Lettering::Quiet
      };
      build::add(&card, build::text(line, style));
   }
   if facts.url.is_some() {
      let buttons = build::row(0, Gap::Small)?;
      let tag = COPY_LINK + u32::try_from(index).unwrap_or(0);
      build::add(
         &buttons,
         build::button(tag, "Copy link", ButtonLook::Second),
      );
      build::add(&card, Some(buttons));
   }
   Some(card)
}

fn show(files: &[FileFacts]) -> Option<()> {
   let root = build::column(0, Gap::Medium)?;
   let warned = files.iter().filter(|file| file.warning.is_some()).count();
   if warned > 0 {
      let note = if warned == 1 {
         "One file is not what its name says. Be careful before opening it.".to_owned()
      } else {
         format!("{warned} files are not what their names say. Be careful before opening them.")
      };
      build::add(&root, build::colored(&note, Lettering::Label, WARNING));
   }
   for (index, facts) in files.iter().enumerate() {
      build::add(&root, file_card(index, facts));
   }
   let footer = build::row(0, Gap::Small)?;
   build::add(&footer, build::button(CLOSE, "Close", ButtonLook::Second));
   let subtitle = if files.len() == 1 {
      "1 file".to_owned()
   } else {
      format!("{} files", files.len())
   };
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "File details".to_owned(),
         subtitle: Some(subtitle),
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )
   .inspect_err(|err| app::warn(&format!("file-details: dialog: {}", err.name())))
   .ok()?;
   SHOWN.set(Some(Shown {
      _mounted: mounted,
      _nodes:   vec![root, footer],
      links:    files.iter().map(|file| file.url.clone()).collect(),
   }));
   Some(())
}

fn note_for(files: &[FileFacts]) -> Option<(String, u32)> {
   let mut lines = Vec::new();
   let mut color = CAUTION;
   for file in files {
      if let Some(warning) = &file.warning {
         lines.push(format!(
            "{}: {warning}. Be careful before opening it.",
            file.name
         ));
         color = WARNING;
      } else if file.caution.is_some() {
         lines.push(format!(
            "{} is a program. Only run it if you trust the sender.",
            file.name
         ));
      }
   }
   (!lines.is_empty()).then(|| (lines.join("\n"), color))
}

async fn look_up(id: u64) {
   let note = past::message(id)
      .await
      .and_then(|message| note_for(&gather(&message)));
   let shown = note.is_some();
   NOTES.with_borrow_mut(|notes| notes.remember(id, note));
   if shown {
      DECORATOR.with_borrow(|decorator| {
         if let Some(decorator) = decorator {
            decorator.refresh(Some(id));
         }
      });
   }
}

struct FileDetails;

#[velacord_sdk::plugin(
   description: "Warns right in the chat when a file is a program or not what its name says, and adds a File details message action with the type, size, dimensions and link expiry of every attachment",
   version: "1.1.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FileDetails {
   async fn start() -> Result<(), String> {
      let action = menus::add(ROW, Menu::Message, &Row {
         face:       Choice {
            label:  "File details".to_owned(),
            icon:   Some(Icon::Named("CircleInformation".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      if let Ok(decorator) = marks::add(NOTE, Place::MessageContent, 1) {
         DECORATOR.set(Some(decorator));
      }
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let note = NOTES.with_borrow_mut(|notes| {
         match notes.found.get(&id) {
            Some(note) => note.clone(),
            None => {
               notes.remember(id, None);
               app::later(NOTE, id);
               None
            },
         }
      })?;
      let (text, color) = note;
      Some(Drawing {
         pieces: vec![
            Piece {
               text:    String::new(),
               color:   None,
               symbols: vec![Symbol {
                  art:   Art::Still(ALERT_ICON.to_owned()),
                  color: Some(OPAQUE | color),
                  link:  None,
               }],
            },
            Piece {
               text:    format!(" {text}"),
               color:   Some(OPAQUE | color),
               symbols: Vec::new(),
            },
         ],
         wash:   None,
      })
   }

   async fn later(_tag: u32, id: u64) {
      look_up(id).await;
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      !message.list("attachments").is_empty()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let files = gather(message);
      if files.is_empty() {
         screen::toast("This message has no files");
         return;
      }
      SHOWN.set(None);
      if show(&files).is_none() {
         screen::toast("The file details could not be opened");
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (CLOSE, Touch::Pressed) | (_, Touch::Closed) => {
            SHOWN.set(None);
         },
         (tag, Touch::Pressed) if tag >= COPY_LINK => {
            let link = SHOWN.with_borrow(|shown| {
               shown
                  .as_ref()?
                  .links
                  .get(usize::try_from(tag - COPY_LINK).ok()?)
                  .cloned()
                  .flatten()
            });
            match link {
               Some(link) => {
                  screen::copy(&link);
                  screen::toast("Link copied");
               },
               None => screen::toast("This file has no link to copy"),
            }
         },
         _ => {},
      }
   }
}
