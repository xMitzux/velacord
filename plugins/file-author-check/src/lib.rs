use std::cell::RefCell;

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   http::{
      Method,
      Request,
      fetch,
   },
   log::{
      Level,
      write,
   },
   ui::notify,
};
use velacord_sdk::Event;

const MOST_BYTES: u64 = 25 * 1024 * 1024;
const MOST_UNPACKED: usize = 2 * 1024 * 1024;
const MOST_STREAMS: usize = 40;
const OFFICE: &[&str] = &["docx", "xlsx", "pptx", "docm", "xlsm", "pptm", "dotx", "odt", "ods", "odp"];

thread_local! {
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
}

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
   Some(usize::from(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?)))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
   usize::try_from(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?)).ok()
}

fn zip_entry(bytes: &[u8], wanted: &str) -> Option<Vec<u8>> {
   let search_from = bytes.len().saturating_sub(65_557);
   let end = (search_from..bytes.len().saturating_sub(21)).rev().find(|at| bytes[*at..].starts_with(b"PK\x05\x06"))?;
   let count = u16_at(bytes, end + 10)?;
   let mut at = u32_at(bytes, end + 16)?;
   for _ in 0..count {
      if !bytes.get(at..)?.starts_with(b"PK\x01\x02") {
         return None;
      }
      let method = u16_at(bytes, at + 10)?;
      let packed = u32_at(bytes, at + 20)?;
      let name_len = u16_at(bytes, at + 28)?;
      let extra_len = u16_at(bytes, at + 30)?;
      let comment_len = u16_at(bytes, at + 32)?;
      let local = u32_at(bytes, at + 42)?;
      let name = bytes.get(at + 46..at + 46 + name_len)?;
      if name == wanted.as_bytes() {
         let local_name = u16_at(bytes, local + 26)?;
         let local_extra = u16_at(bytes, local + 28)?;
         let start = local + 30 + local_name + local_extra;
         let data = bytes.get(start..start + packed)?;
         return match method {
            0 => Some(data.to_vec()),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, MOST_UNPACKED).ok(),
            _ => None,
         };
      }
      at += 46 + name_len + extra_len + comment_len;
   }
   None
}

fn unescape(text: &str) -> String {
   text.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'")
}

fn tag_text(xml: &str, tag: &str) -> Option<String> {
   let open = format!("<{tag}");
   let start = xml.find(&open)?;
   let after = xml[start..].find('>')? + start + 1;
   if xml[start..after].ends_with("/>") {
      return None;
   }
   let close = xml[after..].find(&format!("</{tag}>"))? + after;
   let text = unescape(xml[after..close].trim());
   (!text.is_empty() && text.len() < 200).then_some(text)
}

fn office_names(bytes: &[u8]) -> Vec<(&'static str, String)> {
   let mut found = Vec::new();
   if let Some(core) = zip_entry(bytes, "docProps/core.xml").and_then(|xml| String::from_utf8(xml).ok()) {
      if let Some(name) = tag_text(&core, "dc:creator") {
         found.push(("author", name));
      }
      if let Some(name) = tag_text(&core, "cp:lastModifiedBy") {
         found.push(("last edited by", name));
      }
   }
   if let Some(app) = zip_entry(bytes, "docProps/app.xml").and_then(|xml| String::from_utf8(xml).ok())
      && let Some(name) = tag_text(&app, "Company")
   {
      found.push(("company", name));
   }
   if let Some(meta) = zip_entry(bytes, "meta.xml").and_then(|xml| String::from_utf8(xml).ok()) {
      if let Some(name) = tag_text(&meta, "meta:initial-creator") {
         found.push(("author", name));
      }
      if let Some(name) = tag_text(&meta, "dc:creator") {
         found.push(("last edited by", name));
      }
   }
   found
}

fn pdf_string(text: &str, at: usize) -> Option<String> {
   let rest = text[at..].trim_start();
   if let Some(body) = rest.strip_prefix('(') {
      let mut out = String::new();
      let mut depth = 0;
      let mut escaped = false;
      for letter in body.chars() {
         if escaped {
            out.push(letter);
            escaped = false;
            continue;
         }
         match letter {
            '\\' => escaped = true,
            '(' => {
               depth += 1;
               out.push(letter);
            },
            ')' if depth == 0 => break,
            ')' => {
               depth -= 1;
               out.push(letter);
            },
            _ => out.push(letter),
         }
         if out.len() > 200 {
            return None;
         }
      }
      let clean = out.trim_start_matches('\u{FEFF}').replace('\u{0}', "");
      let clean = clean.trim().to_owned();
      return (!clean.is_empty() && clean.chars().any(char::is_alphabetic)).then_some(clean);
   }
   let hex = rest.strip_prefix('<')?.split('>').next()?;
   let bytes = (0..hex.len() / 2).filter_map(|at| u8::from_str_radix(hex.get(at * 2..at * 2 + 2)?, 16).ok()).collect::<Vec<_>>();
   let text = if bytes.starts_with(&[0xFE, 0xFF]) {
      let units = bytes[2..].chunks(2).filter_map(|pair| Some(u16::from_be_bytes([*pair.first()?, *pair.get(1)?]))).collect::<Vec<_>>();
      String::from_utf16_lossy(&units)
   } else {
      String::from_utf8_lossy(&bytes).into_owned()
   };
   let text = text.trim().to_owned();
   (!text.is_empty() && text.chars().any(char::is_alphabetic)).then_some(text)
}

fn pdf_scan(text: &str, found: &mut Vec<(&'static str, String)>) {
   if let Some(at) = text.find("/Author") {
      if let Some(name) = pdf_string(text, at + 7) {
         found.push(("author", name));
      }
   }
   if let Some(name) = tag_text(text, "dc:creator").and_then(|block| tag_text(&block, "rdf:li").or(Some(block))) {
      let clean = name.split('<').next().unwrap_or_default().trim().to_owned();
      if !clean.is_empty() {
         found.push(("author", clean));
      }
   }
}

fn pdf_names(bytes: &[u8]) -> Vec<(&'static str, String)> {
   let raw = String::from_utf8_lossy(bytes);
   let mut found = Vec::new();
   pdf_scan(&raw, &mut found);
   if !found.is_empty() {
      return found;
   }
   let mut from = 0;
   for _ in 0..MOST_STREAMS {
      let Some(at) = raw[from..].find("stream") else {
         break;
      };
      let mut start = from + at + 6;
      if raw[start..].starts_with("\r\n") {
         start += 2;
      } else if raw[start..].starts_with('\n') {
         start += 1;
      }
      let end = raw[start..].find("endstream").map_or(raw.len(), |stop| start + stop);
      from = end.max(start);
      let Some(chunk) = bytes.get(start..end.min(bytes.len())) else {
         break;
      };
      if let Ok(open) = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(chunk, MOST_UNPACKED) {
         let text = String::from_utf8_lossy(&open);
         if text.contains("/Author") || text.contains("dc:creator") {
            pdf_scan(&text, &mut found);
            if !found.is_empty() {
               break;
            }
         }
      }
   }
   found
}

fn extension(name: &str) -> String {
   name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default()
}

async fn check(filename: String, url: String) {
   let response = match fetch(Request {
      method: Method::Get,
      url,
      headers: Vec::new(),
      body: None,
   })
   .await
   {
      Ok(response) if response.status == 200 => response,
      Ok(response) => {
         write(Level::Info, &format!("file-author-check: HTTP {}", response.status));
         return;
      },
      Err(err) => {
         write(Level::Info, &format!("file-author-check: download failed: {err:?}"));
         return;
      },
   };
   let ext = extension(&filename);
   let mut found = if ext == "pdf" { pdf_names(&response.body) } else { office_names(&response.body) };
   found.dedup_by(|a, b| a.1 == b.1);
   if found.is_empty() {
      return;
   }
   let listed = found.iter().map(|(what, name)| format!("{what}: {name}")).collect::<Vec<_>>().join(", ");
   notify(
      "Your file shows a name",
      Some(&format!(
         "{filename} carries {listed}. Anyone who downloads it can read this. If that is your real name, delete the message and send the file again after removing it in the file's properties"
      )),
      true,
   );
}

struct FileAuthorCheck;

#[velacord_sdk::plugin(
   grants: [gateway, http],
   description: "After you send a PDF or Office file, checks whether it carries an author or company name and tells you, since that often is your real name",
   version: "1.0.1",
   author: "Velacord",
   warning: "Downloads the PDF or Office file you just sent from Discord by itself to check it on your PC. Nothing is uploaded",
   enabled: false,
)]
impl Plugin for FileAuthorCheck {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  current_user(),
      };
      let hook = subscribe(0, Event::MessageCreate.name(), all)?;
      HOOKS.set(vec![hook]);
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      let me = current_user();
      let author = json.get("author").and_then(|author| author.get("id")).and_then(|id| id.unsigned());
      if me.is_none() || author != me {
         return;
      }
      let files = json.get("attachments").map(|list| list.items()).unwrap_or_default();
      for file in files {
         let Some(filename) = file.get("filename").and_then(|name| name.text()) else {
            continue;
         };
         let ext = extension(&filename);
         if ext != "pdf" && !OFFICE.contains(&ext.as_str()) {
            continue;
         }
         let size = file.get("size").and_then(|size| size.unsigned()).unwrap_or(0);
         if size > MOST_BYTES {
            continue;
         }
         let Some(url) = file.get("url").and_then(|url| url.text()).or_else(|| file.get("proxy_url").and_then(|url| url.text())) else {
            continue;
         };
         check(filename, url).await;
      }
   }
}
