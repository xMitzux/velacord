use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Trouble,
   app,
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
      Align,
      Button,
      ButtonLook,
      Card,
      Gap,
      Lettering,
      Node,
      Part,
      Scroll,
      Stack,
      Stat,
      Touch,
      Words,
   },
   web::{
      self,
      WebTrouble,
   },
};

const ROOT: u32 = 1;
const COPY: u32 = 2;
const CLOSE: u32 = 3;
const SUMMARY: u32 = 4;
const WARNING: u32 = 5;
const INLINE_DIRECTORY_BYTES: u64 = 1 << 20;
const MAX_ACTIVE: usize = 2;
const MAX_REMEMBERED: usize = 2000;
const NAMES_SHOWN: usize = 3;
const OPAQUE: u32 = 0xFF00_0000;
const MUTED: u32 = 0xFF80_848E;
const HARMLESS_LOOKING: [&str; 16] = [
   "pdf", "jpg", "jpeg", "png", "gif", "txt", "doc", "docx", "xls", "xlsx", "mp3", "mp4", "mov",
   "zip", "rar", "webp",
];
const BOX_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M4 5h16v4H4zM5 10h14v9H5zM10 12h4v2h-4z"/></svg>"#;
const ALERT_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M12 3l10 18H2zM11 9v6h2V9zm0 7.5v2h2v-2z"/></svg>"#;
const END_RECORD: u32 = 0x0605_4b50;
const ZIP64_LOCATOR: u32 = 0x0706_4b50;
const ZIP64_END: u32 = 0x0606_4b50;
const DIRECTORY_ENTRY: u32 = 0x0201_4b50;
const END_RECORD_SIZE: usize = 22;
const TAIL_BYTES: u64 = 65_557;
const MAX_DIRECTORY_BYTES: u64 = 16 << 20;
const MAX_SHOWN: usize = 400;
const WARNING_RED: u32 = 0xED4245;
const VIOLET: u32 = 0x7C5CF6;
const BLUE: u32 = 0x5B8DEF;
const GREEN: u32 = 0x57F287;
const RISKY: [&str; 22] = [
   "exe", "scr", "bat", "cmd", "com", "pif", "msi", "msix", "js", "jse", "vbs", "vbe", "wsf",
   "ps1", "lnk", "jar", "hta", "cpl", "dll", "reg", "appx", "iso",
];

struct Entry {
   name:      String,
   size:      u64,
   packed:    u64,
   folder:    bool,
   encrypted: bool,
}

struct Shown {
   _mounted: screen::Shown,
   listing:  String,
}

thread_local! {
   static ACTION: RefCell<Option<menus::Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn is_zip(name: &str) -> bool {
   name.to_ascii_lowercase().ends_with(".zip")
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u64> {
   let slice = bytes.get(at..at + 2)?;
   Some(u64::from(u16::from_le_bytes([slice[0], slice[1]])))
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u64> {
   let slice = bytes.get(at..at + 4)?;
   Some(u64::from(u32::from_le_bytes([
      slice[0], slice[1], slice[2], slice[3],
   ])))
}

fn read_u64(bytes: &[u8], at: usize) -> Option<u64> {
   let slice = bytes.get(at..at + 8)?;
   let mut word = [0u8; 8];
   word.copy_from_slice(slice);
   Some(u64::from_le_bytes(word))
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
   headers
      .iter()
      .find(|(key, _)| key.eq_ignore_ascii_case(name))
      .map(|(_, value)| value.as_str())
}

struct Chunk {
   start: u64,
   total: u64,
   bytes: Vec<u8>,
}

fn fetch_problem(err: &WebTrouble) -> String {
   match err {
      WebTrouble::TooBig => "This file is too big to preview".to_owned(),
      WebTrouble::TooSlow => "Discord took too long to send the file".to_owned(),
      WebTrouble::BadUrl | WebTrouble::Broken(_) => "Couldn't download this file".to_owned(),
   }
}

async fn get_range(url: &str, range: &str) -> Result<Chunk, String> {
   let response = web::fetch(web::Request {
      method:  web::Method::Get,
      url:     url.to_owned(),
      headers: vec![("Range".to_owned(), format!("bytes={range}"))],
      body:    None,
   })
   .await
   .map_err(|err| {
      app::warn(&format!("zip download failed: {err:?}"));
      fetch_problem(&err)
   })?;
   match response.status {
      206 => {
         let content_range = header(&response.headers, "content-range").unwrap_or_default();
         let (span, total) = content_range
            .trim_start_matches("bytes ")
            .split_once('/')
            .ok_or_else(|| "Couldn't read this file".to_owned())?;
         let start = span
            .split_once('-')
            .and_then(|(start, _)| start.trim().parse::<u64>().ok())
            .ok_or_else(|| "Couldn't read this file".to_owned())?;
         let total = total
            .trim()
            .parse::<u64>()
            .unwrap_or(start + response.body.len() as u64);
         Ok(Chunk {
            start,
            total,
            bytes: response.body,
         })
      },
      200 => {
         Ok(Chunk {
            start: 0,
            total: response.body.len() as u64,
            bytes: response.body,
         })
      },
      403 | 404 => Err("This file is no longer available".to_owned()),
      status => {
         app::warn(&format!("zip-preview: download answered {status}"));
         Err("Couldn't download this file".to_owned())
      },
   }
}

fn slice_of(piece: &Chunk, from: u64, length: u64) -> Option<&[u8]> {
   let begin = usize::try_from(from.checked_sub(piece.start)?).ok()?;
   let end = begin.checked_add(usize::try_from(length).ok()?)?;
   piece.bytes.get(begin..end)
}

struct Directory {
   offset:  u64,
   size:    u64,
   entries: u64,
}

fn find_directory(tail: &Chunk) -> Result<Directory, String> {
   let bytes = &tail.bytes;
   let not_zip = || "This doesn't look like a ZIP file".to_owned();
   if bytes.len() < END_RECORD_SIZE {
      return Err(not_zip());
   }
   let found = (0..=bytes.len() - END_RECORD_SIZE)
      .rev()
      .find(|&at| read_u32(bytes, at) == Some(u64::from(END_RECORD)))
      .ok_or_else(not_zip)?;
   let mut directory = Directory {
      entries: read_u16(bytes, found + 10).ok_or_else(not_zip)?,
      size:    read_u32(bytes, found + 12).ok_or_else(not_zip)?,
      offset:  read_u32(bytes, found + 16).ok_or_else(not_zip)?,
   };
   let needs_zip64 = directory.entries == 0xffff
      || directory.size == 0xffff_ffff
      || directory.offset == 0xffff_ffff;
   let locator = found.checked_sub(20);
   if let Some(locator) = locator.filter(|_| needs_zip64)
      && read_u32(bytes, locator) == Some(u64::from(ZIP64_LOCATOR))
   {
      let record_at = read_u64(bytes, locator + 8).ok_or_else(not_zip)?;
      let record = slice_of(tail, record_at, 56)
         .ok_or_else(|| "This ZIP file uses a layout that can't be previewed".to_owned())?;
      if read_u32(record, 0) != Some(u64::from(ZIP64_END)) {
         return Err(not_zip());
      }
      directory = Directory {
         entries: read_u64(record, 32).ok_or_else(not_zip)?,
         size:    read_u64(record, 40).ok_or_else(not_zip)?,
         offset:  read_u64(record, 48).ok_or_else(not_zip)?,
      };
   }
   Ok(directory)
}

fn zip64_sizes(extra: &[u8], size: &mut u64, packed: &mut u64) {
   let mut at = 0;
   while at + 4 <= extra.len() {
      let (Some(kind), Some(length)) = (read_u16(extra, at), read_u16(extra, at + 2)) else {
         return;
      };
      let length = usize::try_from(length).unwrap_or(usize::MAX);
      let body_start = at + 4;
      let Some(body) = extra.get(body_start..body_start.saturating_add(length)) else {
         return;
      };
      if kind == 1 {
         let mut cursor = 0;
         if *size == 0xffff_ffff
            && let Some(value) = read_u64(body, cursor)
         {
            *size = value;
            cursor += 8;
         }
         if *packed == 0xffff_ffff
            && let Some(value) = read_u64(body, cursor)
         {
            *packed = value;
         }
         return;
      }
      at = body_start + length;
   }
}

fn parse_entries(bytes: &[u8]) -> Vec<Entry> {
   let mut entries = Vec::new();
   let mut at = 0;
   while read_u32(bytes, at) == Some(u64::from(DIRECTORY_ENTRY)) {
      let (Some(flags), Some(packed), Some(size), Some(name_len), Some(extra_len), Some(note_len)) = (
         read_u16(bytes, at + 8),
         read_u32(bytes, at + 20),
         read_u32(bytes, at + 24),
         read_u16(bytes, at + 28),
         read_u16(bytes, at + 30),
         read_u16(bytes, at + 32),
      ) else {
         break;
      };
      let to_usize = |value: u64| usize::try_from(value).unwrap_or(usize::MAX);
      let name_start = at + 46;
      let name_end = name_start.saturating_add(to_usize(name_len));
      let extra_end = name_end.saturating_add(to_usize(extra_len));
      let Some(raw_name) = bytes.get(name_start..name_end) else {
         break;
      };
      let (mut size, mut packed) = (size, packed);
      if let Some(extra) = bytes.get(name_end..extra_end) {
         zip64_sizes(extra, &mut size, &mut packed);
      }
      let name = String::from_utf8_lossy(raw_name).replace('\\', "/");
      entries.push(Entry {
         folder: name.ends_with('/'),
         name,
         size,
         packed,
         encrypted: flags & 1 == 1,
      });
      at = extra_end.saturating_add(to_usize(note_len));
   }
   entries
}

enum Listing {
   Entries(u64, Vec<Entry>),
   TooMany(u64),
}

async fn read_listing_within(url: &str, limit: u64) -> Result<Listing, String> {
   let tail = get_range(url, &format!("-{TAIL_BYTES}")).await?;
   let directory = find_directory(&tail)?;
   if directory.size > limit {
      return Ok(Listing::TooMany(directory.entries));
   }
   let bytes = match slice_of(&tail, directory.offset, directory.size) {
      Some(bytes) => bytes.to_vec(),
      None => {
         let last = directory.offset + directory.size.saturating_sub(1);
         let piece = get_range(url, &format!("{}-{last}", directory.offset)).await?;
         slice_of(&piece, directory.offset, directory.size)
            .ok_or_else(|| "Couldn't read the list of files".to_owned())?
            .to_vec()
      },
   };
   let entries = parse_entries(&bytes);
   if entries.is_empty() && directory.entries > 0 {
      return Err("Couldn't read the list of files".to_owned());
   }
   Ok(Listing::Entries(tail.total, entries))
}

async fn read_listing(url: &str) -> Result<(u64, Vec<Entry>), String> {
   match read_listing_within(url, MAX_DIRECTORY_BYTES).await? {
      Listing::Entries(total, entries) => Ok((total, entries)),
      Listing::TooMany(_) => Err("This ZIP file lists too many files to preview".to_owned()),
   }
}

#[expect(clippy::cast_precision_loss, reason = "sizes shown rounded")]
fn size_text(bytes: u64) -> String {
   const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
   if bytes < 1024 {
      return format!("{bytes} B");
   }
   let mut value = bytes as f64 / 1024.0;
   let mut unit = 0;
   while value >= 1024.0 && unit < UNITS.len() - 1 {
      value /= 1024.0;
      unit += 1;
   }
   if value >= 100.0 {
      format!("{value:.0} {}", UNITS[unit])
   } else {
      format!("{value:.1} {}", UNITS[unit])
   }
}

fn risky(name: &str) -> bool {
   name
      .rsplit_once('.')
      .is_some_and(|(_, extension)| RISKY.contains(&extension.to_ascii_lowercase().as_str()))
}

fn line(entry: &Entry) -> String {
   if entry.folder {
      return entry.name.clone();
   }
   let lock = if entry.encrypted { ", locked" } else { "" };
   format!("{}  ({}{lock})", entry.name, size_text(entry.size))
}

fn text_node(value: String, style: Lettering, color: Option<u32>) -> Result<Node, Trouble> {
   Node::new(
      ROOT,
      &Part::Words(Words {
         text: value,
         lettering: style,
         color,
      }),
   )
}

fn stack(gap: Gap) -> Stack {
   Stack {
      gap,
      align: Align::Stretch,
      wraps: false,
   }
}

fn button(tag: u32, label: &str, style: ButtonLook) -> Result<Node, Trouble> {
   Node::new(
      tag,
      &Part::Button(Button {
         label:    label.to_owned(),
         icon:     None,
         look:     style,
         active:   false,
         disabled: false,
      }),
   )
}

fn card(title: &str, accent: u32) -> Result<Node, Trouble> {
   Node::new(
      ROOT,
      &Part::Card(Card {
         title: Some(title.to_owned()),
         edge:  Some(accent),
      }),
   )
   .or_else(|_| {
      let fallback = Node::new(ROOT, &Part::Column(stack(Gap::Small)))?;
      fallback.put(&text_node(title.to_owned(), Lettering::Title, None)?, None);
      Ok(fallback)
   })
}

fn stat(
   parent: &Node,
   label: &str,
   value: String,
   hint: Option<&str>,
   accent: u32,
) -> Result<(), Trouble> {
   let tile = Node::new(
      ROOT,
      &Part::Stat(Stat {
         label: label.to_owned(),
         value: value.clone(),
         hint:  hint.map(str::to_owned),
         color: Some(accent),
      }),
   )
   .or_else(|_| {
      let fallback = Node::new(ROOT, &Part::Column(stack(Gap::Tiny)))?;
      fallback.put(&text_node(label.to_owned(), Lettering::Label, None)?, None);
      fallback.put(&text_node(value, Lettering::Title, None)?, None);
      if let Some(hint) = hint {
         fallback.put(&text_node(hint.to_owned(), Lettering::Quiet, None)?, None);
      }
      Ok::<Node, Trouble>(fallback)
   })?;
   parent.put(&tile, None);
   Ok(())
}

fn entry_row(entry: &Entry) -> Result<Node, Trouble> {
   let row = Node::new(
      ROOT,
      &Part::Row(Stack {
         gap:   Gap::Small,
         align: Align::Middle,
         wraps: true,
      }),
   )?;
   let color = (!entry.folder && risky(&entry.name)).then_some(WARNING_RED);
   let style = if entry.folder {
      Lettering::Quiet
   } else {
      Lettering::Normal
   };
   row.put(&text_node(entry.name.clone(), style, color)?, None);
   if !entry.folder {
      let lock = if entry.encrypted {
         " \u{b7} locked"
      } else {
         ""
      };
      row.put(
         &text_node(
            format!("{}{lock}", size_text(entry.size)),
            Lettering::Quiet,
            None,
         )?,
         None,
      );
   }
   Ok(row)
}

fn show(file: &str, total: u64, entries: &[Entry]) -> Result<(), Trouble> {
   let files = entries
      .iter()
      .filter(|entry| !entry.folder)
      .collect::<Vec<_>>();
   let unpacked = files.iter().map(|entry| entry.size).sum::<u64>();
   let packed = files.iter().map(|entry| entry.packed).sum::<u64>();
   let root = Node::new(ROOT, &Part::Column(stack(Gap::Medium)))?;
   let risky_files = files.iter().filter(|entry| risky(&entry.name)).count();
   let tiles = Node::new(
      ROOT,
      &Part::Row(Stack {
         gap:   Gap::Small,
         align: Align::Start,
         wraps: true,
      }),
   )?;
   let folders = entries.len() - files.len();
   let folder_hint = match folders {
      0 => None,
      1 => Some("and 1 folder".to_owned()),
      count => Some(format!("and {count} folders")),
   };
   stat(
      &tiles,
      "Files",
      files.len().to_string(),
      folder_hint.as_deref(),
      VIOLET,
   )?;
   stat(&tiles, "Unpacked", size_text(unpacked), None, BLUE)?;
   stat(&tiles, "Download", size_text(total), None, BLUE)?;
   if risky_files > 0 {
      stat(
         &tiles,
         "Programs",
         risky_files.to_string(),
         Some("programs or scripts"),
         WARNING_RED,
      )?;
   } else {
      stat(
         &tiles,
         "Programs",
         "\u{2014}".to_owned(),
         Some("no programs or scripts"),
         GREEN,
      )?;
   }
   root.put(&tiles, None);
   let locked = files.iter().any(|entry| entry.encrypted);
   let bomb = packed > 0 && unpacked / packed.max(1) > 100 && unpacked > 1 << 30;
   if risky_files > 0 || locked || bomb {
      let accent = if risky_files > 0 || bomb {
         WARNING_RED
      } else {
         BLUE
      };
      let notes = card("Be careful", accent)?;
      if risky_files > 0 {
         let warning = if risky_files == 1 {
            "This archive contains a program or script. Only open it if you trust the sender."
               .to_owned()
         } else {
            format!(
               "This archive contains {risky_files} programs or scripts. Only open them if you trust the sender."
            )
         };
         notes.put(
            &text_node(warning, Lettering::Label, Some(WARNING_RED))?,
            None,
         );
      }
      if locked {
         notes.put(
            &text_node(
               "Some files are password protected.".to_owned(),
               Lettering::Quiet,
               None,
            )?,
            None,
         );
      }
      if bomb {
         notes.put(
            &text_node(
               format!(
                  "Unpacking this would take {}, far more than the download. Be careful.",
                  size_text(unpacked)
               ),
               Lettering::Label,
               Some(WARNING_RED),
            )?,
            None,
         );
      }
      root.put(&notes, None);
   }
   let contents = card("Contents", VIOLET)?;
   let scroll = Node::new(
      ROOT,
      &Part::Scroll(Scroll {
         tallest: Some(420),
         columns: 1,
      }),
   )?;
   let list = Node::new(ROOT, &Part::Column(stack(Gap::Tiny)))?;
   if entries.is_empty() {
      list.put(
         &text_node("This archive is empty.".to_owned(), Lettering::Quiet, None)?,
         None,
      );
   }
   for entry in entries.iter().take(MAX_SHOWN) {
      list.put(&entry_row(entry)?, None);
   }
   if entries.len() > MAX_SHOWN {
      list.put(
         &text_node(
            format!("and {} more", entries.len() - MAX_SHOWN),
            Lettering::Quiet,
            None,
         )?,
         None,
      );
   }
   scroll.put(&list, None);
   contents.put(&scroll, None);
   root.put(&contents, None);
   let footer = Node::new(
      ROOT,
      &Part::Row(Stack {
         gap:   Gap::Small,
         align: Align::Middle,
         wraps: false,
      }),
   )?;
   footer.put(&button(COPY, "Copy file list", ButtonLook::Second)?, None);
   footer.put(&button(CLOSE, "Close", ButtonLook::Main)?, None);
   let count = match files.len() {
      1 => "1 file".to_owned(),
      count => format!("{count} files"),
   };
   let subtitle = format!(
      "{count}, {} unpacked, {} download",
      size_text(unpacked),
      size_text(total)
   );
   let mounted = screen::open_dialog(
      &Dialog {
         title:    file.to_owned(),
         subtitle: Some(subtitle),
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )?;
   let listing = entries.iter().map(line).collect::<Vec<_>>().join("\n");
   SHOWN.set(Some(Shown {
      _mounted: mounted,
      listing,
   }));
   Ok(())
}

fn zips(message: &Message) -> Vec<(String, String)> {
   message
      .list("attachments")
      .iter()
      .filter_map(|attachment| {
         let name = attachment.text("filename")?;
         let url = attachment.text("url")?;
         is_zip(&name).then_some((name, url))
      })
      .collect()
}

fn cache_key(url: &str) -> String {
   url.split(['?', '#']).next().unwrap_or(url).to_owned()
}

fn short_name(name: &str) -> &str {
   name
      .trim_end_matches('/')
      .rsplit('/')
      .next()
      .unwrap_or(name)
}

fn disguised(name: &str) -> bool {
   let base = short_name(name).to_ascii_lowercase();
   let mut parts = base.rsplit('.');
   let (Some(last), Some(inner)) = (parts.next(), parts.next()) else {
      return false;
   };
   parts.next().is_some() && RISKY.contains(&last) && HARMLESS_LOOKING.contains(&inner)
}

struct Glance {
   files:      u64,
   plain:      Vec<String>,
   plain_left: usize,
   risky:      Vec<String>,
   risky_left: usize,
   locked:     bool,
   listed:     bool,
}

enum Peek {
   Pending,
   Failed,
   Ready(Glance),
}

#[derive(Default)]
struct Inline {
   messages:      HashMap<u64, Vec<(String, String)>>,
   message_order: VecDeque<u64>,
   asked:         HashSet<u64>,
   peeks:         HashMap<String, Peek>,
   peek_order:    VecDeque<String>,
   waiting:       HashMap<String, Vec<u64>>,
   queue:         VecDeque<(String, String)>,
   active:        usize,
}

impl Inline {
   fn remember_message(&mut self, id: u64, found: Vec<(String, String)>) {
      if self.messages.insert(id, found).is_none() {
         self.message_order.push_back(id);
      }
      while self.message_order.len() > MAX_REMEMBERED {
         if let Some(old) = self.message_order.pop_front() {
            self.messages.remove(&old);
            self.asked.remove(&old);
         }
      }
   }

   fn remember_peek(&mut self, key: String, peek: Peek) {
      if self.peeks.insert(key.clone(), peek).is_none() {
         self.peek_order.push_back(key);
      }
      while self.peek_order.len() > MAX_REMEMBERED {
         if let Some(old) = self.peek_order.pop_front() {
            self.peeks.remove(&old);
         }
      }
   }
}

thread_local! {
   static INLINE: RefCell<Inline> = RefCell::new(Inline::default());
   static DECORATORS: RefCell<Vec<Marker>> = const { RefCell::new(Vec::new()) };
}

fn glance_of(listing: Listing) -> Glance {
   match listing {
      Listing::TooMany(count) => {
         Glance {
            files:      count,
            plain:      Vec::new(),
            plain_left: 0,
            risky:      Vec::new(),
            risky_left: 0,
            locked:     false,
            listed:     false,
         }
      },
      Listing::Entries(_, entries) => {
         let files = entries
            .iter()
            .filter(|entry| !entry.folder)
            .collect::<Vec<_>>();
         let (risky_files, plain_files): (Vec<_>, Vec<_>) =
            files.iter().partition(|entry| risky(&entry.name));
         let named = |entry: &&&Entry| {
            let name = short_name(&entry.name).to_owned();
            if disguised(&entry.name) {
               format!("{name} (fake ending)")
            } else {
               name
            }
         };
         Glance {
            files:      files.len() as u64,
            plain:      plain_files.iter().take(NAMES_SHOWN).map(named).collect(),
            plain_left: plain_files.len().saturating_sub(NAMES_SHOWN),
            risky:      risky_files.iter().take(NAMES_SHOWN).map(named).collect(),
            risky_left: risky_files.len().saturating_sub(NAMES_SHOWN),
            locked:     files.iter().any(|entry| entry.encrypted),
            listed:     true,
         }
      },
   }
}

fn names_with_rest(names: &[String], left: usize) -> String {
   let mut text = names.join(", ");
   if left > 0 {
      text.push_str(&format!(", +{left} more"));
   }
   text
}

fn summary_line(name: &str, glance: &Glance) -> String {
   if !glance.listed {
      return format!(
         "{name} \u{b7} {} items, too many to list here",
         glance.files
      );
   }
   let count = match glance.files {
      0 => return format!("{name} \u{b7} empty"),
      1 => "1 file".to_owned(),
      many => format!("{many} files"),
   };
   let mut text = format!("{name} \u{b7} {count}");
   if !glance.plain.is_empty() {
      text.push_str(" \u{b7} ");
      text.push_str(&names_with_rest(&glance.plain, glance.plain_left));
   }
   if glance.locked {
      text.push_str(" \u{b7} password protected");
   }
   text
}

fn warning_line(glance: &Glance) -> Option<String> {
   if glance.risky.is_empty() {
      return None;
   }
   let total = glance.risky.len() + glance.risky_left;
   let what = if total == 1 {
      "1 program or script"
   } else {
      "programs or scripts"
   };
   let lead = if total == 1 {
      what.to_owned()
   } else {
      format!("{total} {what}")
   };
   Some(format!(
      "{lead} inside: {}. Only open if you trust the sender.",
      names_with_rest(&glance.risky, glance.risky_left)
   ))
}

fn glyph(svg: &str, color: u32) -> Symbol {
   Symbol {
      art:   Art::Still(svg.to_owned()),
      color: Some(color),
      link:  None,
   }
}

fn rendered(lines: Vec<String>, icon: &str, color: Option<u32>) -> Option<Drawing> {
   if lines.is_empty() {
      return None;
   }
   Some(Drawing {
      pieces: vec![
         Piece {
            text:    String::new(),
            color:   None,
            symbols: vec![glyph(icon, color.unwrap_or(MUTED))],
         },
         Piece {
            text: format!(" {}", lines.join("\n")),
            color,
            symbols: Vec::new(),
         },
      ],
      wash:   None,
   })
}

fn redraw(ids: &[u64]) {
   DECORATORS.with_borrow(|decorators| {
      for decorator in decorators {
         for id in ids {
            decorator.refresh(Some(*id));
         }
      }
   });
}

async fn pump() {
   loop {
      let job = INLINE.with_borrow_mut(|state| {
         if state.active >= MAX_ACTIVE {
            return None;
         }
         let job = state.queue.pop_front()?;
         state.active += 1;
         Some(job)
      });
      let Some((key, url)) = job else {
         return;
      };
      let peek = match read_listing_within(&url, INLINE_DIRECTORY_BYTES).await {
         Ok(listing) => Peek::Ready(glance_of(listing)),
         Err(_) => Peek::Failed,
      };
      let waiting = INLINE.with_borrow_mut(|state| {
         state.active = state.active.saturating_sub(1);
         state.remember_peek(key.clone(), peek);
         state.waiting.remove(&key).unwrap_or_default()
      });
      redraw(&waiting);
   }
}

async fn look_up(id: u64) {
   let found = past::message(id)
      .await
      .map(|message| zips(&message))
      .unwrap_or_default();
   let ready = INLINE.with_borrow_mut(|state| {
      let mut ready = false;
      let mut listed = Vec::with_capacity(found.len());
      for (name, url) in found {
         let key = cache_key(&url);
         match state.peeks.get(&key) {
            Some(Peek::Ready(_)) => ready = true,
            Some(Peek::Failed) => {},
            Some(Peek::Pending) => state.waiting.entry(key.clone()).or_default().push(id),
            None => {
               state.remember_peek(key.clone(), Peek::Pending);
               state.waiting.entry(key.clone()).or_default().push(id);
               state.queue.push_back((key.clone(), url));
            },
         }
         listed.push((name, key));
      }
      state.remember_message(id, listed);
      ready
   });
   if ready {
      redraw(&[id]);
   }
   pump().await;
}

fn render_inline(tag: u32, id: u64) -> Option<Drawing> {
   let lines = INLINE.with_borrow_mut(|state| {
      let Some(listed) = state.messages.get(&id) else {
         if state.asked.insert(id) {
            app::later(SUMMARY, id);
         }
         return Vec::new();
      };
      listed
         .iter()
         .filter_map(|(name, key)| {
            let Some(Peek::Ready(glance)) = state.peeks.get(key) else {
               return None;
            };
            if tag == WARNING {
               warning_line(glance)
            } else {
               Some(summary_line(name, glance))
            }
         })
         .collect::<Vec<_>>()
   });
   if tag == WARNING {
      rendered(lines, ALERT_ICON, Some(OPAQUE | WARNING_RED))
   } else {
      rendered(lines, BOX_ICON, None)
   }
}

struct ZipPreview;

#[velacord_sdk::plugin(
   description: "Shows what is inside ZIP files right in the chat, with programs and scripts marked in red, and the full list a right click away",
   warning: "Downloads parts of a ZIP file from Discord by itself when one is shown in a chat, to list what is inside. Nothing is uploaded",
   version: "1.2.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ZipPreview {
   async fn start() -> Result<(), String> {
      let action = menus::add(ROOT, Menu::Message, &Row {
         face:       Choice {
            label:  "Preview ZIP contents".to_owned(),
            icon:   Some(Icon::Named("MagnifyingGlass".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      let content = Place::MessageContent.name();
      let decorators = [(SUMMARY, 2), (WARNING, 1)]
         .into_iter()
         .filter_map(|(tag, priority)| marks::add(tag, content, priority).ok())
         .collect();
      DECORATORS.set(decorators);
      Ok(())
   }

   fn draw(tag: u32, id: u64) -> Option<Drawing> {
      render_inline(tag, id)
   }

   async fn later(_tag: u32, id: u64) {
      look_up(id).await;
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message.list("attachments").iter().any(|attachment| {
         attachment
            .text("filename")
            .is_some_and(|name| is_zip(&name))
      })
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let found = zips(message);
      let picked = match found.len() {
         0 => {
            screen::toast("This message has no ZIP file");
            return;
         },
         1 => 0,
         _ => {
            let options = found
               .iter()
               .map(|(name, _)| {
                  Choice {
                     label:  name.clone(),
                     icon:   None,
                     danger: false,
                  }
               })
               .collect();
            let Some(index) = screen::ask(Some("Which ZIP file?".to_owned()), None, options).await
            else {
               return;
            };
            usize::try_from(index).unwrap_or(usize::MAX)
         },
      };
      let Some((name, url)) = found.get(picked) else {
         return;
      };
      screen::toast("Reading the ZIP file");
      match read_listing(url).await {
         Ok((total, entries)) if entries.is_empty() => {
            screen::toast(&format!("{name} is empty ({})", size_text(total)));
         },
         Ok((total, entries)) => {
            if let Err(err) = show(name, total, &entries) {
               app::warn(&format!("zip dialog failed: {err:?}"));
               screen::toast("Couldn't open the preview");
            }
         },
         Err(why) => screen::toast(&why),
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (ROOT, Touch::Closed) | (CLOSE, Touch::Pressed) => SHOWN.set(None),
         (COPY, Touch::Pressed) => {
            SHOWN.with_borrow(|shown| {
               if let Some(shown) = shown {
                  screen::copy(&shown.listing);
                  screen::toast("Copied the file list");
               }
            });
         },
         _ => {},
      }
   }
}
