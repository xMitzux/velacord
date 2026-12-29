use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Tree,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen,
   web::{
      self,
      WebTrouble,
   },
};

const MAX_BYTES: usize = 1024 * 1024;

const TEXT_TYPES: [&str; 8] = [
   "text/",
   "application/json",
   "application/xml",
   "application/javascript",
   "application/x-sh",
   "application/toml",
   "application/x-yaml",
   "application/sql",
];

const TEXT_EXTENSIONS: [&str; 52] = [
   "txt",
   "md",
   "log",
   "csv",
   "tsv",
   "json",
   "jsonc",
   "json5",
   "xml",
   "html",
   "htm",
   "css",
   "scss",
   "js",
   "mjs",
   "cjs",
   "ts",
   "tsx",
   "jsx",
   "py",
   "rs",
   "go",
   "java",
   "kt",
   "c",
   "h",
   "cpp",
   "hpp",
   "cs",
   "rb",
   "php",
   "lua",
   "sh",
   "bat",
   "ps1",
   "toml",
   "yaml",
   "yml",
   "ini",
   "cfg",
   "conf",
   "sql",
   "swift",
   "dart",
   "vue",
   "svelte",
   "diff",
   "patch",
   "env",
   "gradle",
   "properties",
   "srt",
];

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

struct TextFile {
   name: String,
   url:  String,
}

fn looks_like_text(attachment: &Tree) -> bool {
   if let Some(kind) = attachment.text("content_type") {
      let kind = kind.to_ascii_lowercase();
      if TEXT_TYPES.iter().any(|prefix| kind.starts_with(prefix)) {
         return true;
      }
   }
   attachment
      .text("filename")
      .and_then(|name| {
         name
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
      })
      .is_some_and(|ext| TEXT_EXTENSIONS.contains(&ext.as_str()))
}

fn text_files(message: &Message) -> Vec<TextFile> {
   message
      .list("attachments")
      .iter()
      .filter(|attachment| looks_like_text(attachment))
      .filter_map(|attachment| {
         let url = attachment
            .text("url")
            .or_else(|| attachment.text("proxy_url"))?;
         Some(TextFile {
            name: attachment
               .text("filename")
               .unwrap_or_else(|| "file".to_owned()),
            url,
         })
      })
      .collect()
}

async fn pick(files: Vec<TextFile>) -> Option<TextFile> {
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
   let picked = screen::ask(Some("Copy which file?".to_owned()), None, rows).await?;
   files.into_iter().nth(usize::try_from(picked).ok()?)
}

async fn download(url: String) -> Result<String, &'static str> {
   let response = web::fetch(web::Request {
      method: web::Method::Get,
      url,
      headers: Vec::new(),
      body: None,
   })
   .await
   .map_err(|err| {
      match err {
         WebTrouble::TooBig => "This file is too large to copy",
         WebTrouble::TooSlow => "The download took too long. Try again",
         _ => "Could not download the file",
      }
   })?;
   if !(200..300).contains(&response.status) {
      return Err("Could not download the file");
   }
   if response.body.len() > MAX_BYTES {
      return Err("This file is too large to copy");
   }
   String::from_utf8(response.body).map_err(|_| "This file does not contain plain text")
}

struct CopyFileContents;

#[velacord_sdk::plugin(
   description: "Adds a message action that copies the text inside a text file attachment",
   version: "1.0.1",
   author: "Velacord",
   warning: "Downloads the file from Discord when you press Copy file contents. Nothing is uploaded",
)]
impl Plugin for CopyFileContents {
   async fn start() -> Result<(), String> {
      let action = menus::add(0u32, Menu::Message, &Row {
         face:       Choice {
            label:  "Copy file contents".to_owned(),
            icon:   Some(Icon::Named("Copy".to_owned())),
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
      !text_files(message).is_empty()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let files = text_files(message);
      if files.is_empty() {
         screen::toast("This message has no text file");
         return;
      }
      let Some(file) = pick(files).await else {
         return;
      };
      match download(file.url).await {
         Ok(text) if text.is_empty() => screen::toast("This file is empty"),
         Ok(text) => {
            screen::copy(&text);
            screen::toast(&format!("Copied the contents of {}", file.name));
         },
         Err(reason) => screen::toast(reason),
      }
   }
}
