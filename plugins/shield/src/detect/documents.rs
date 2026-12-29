use std::sync::LazyLock;

use super::{
   json::Json,
   pattern::Pattern,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
   pub weight: u8,
   pub text:   String,
}

fn hit(weight: u8, text: &str) -> Hit {
   Hit {
      weight,
      text: text.to_owned(),
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Judgement {
   Danger,
   Warn,
   Ok,
}

pub fn judge(hits: &[Hit]) -> Judgement {
   let total = hits.iter().map(|hit| u32::from(hit.weight)).sum::<u32>();
   if hits.iter().any(|hit| hit.weight == 3) || total >= 4 {
      Judgement::Danger
   } else if total >= 2 {
      Judgement::Warn
   } else {
      Judgement::Ok
   }
}

static AUTO_MACRO: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::caseless(
      r"\b(?:Auto_?Open|AutoExec|AutoClose|Auto_Close|Document_Open|Document_Close|DocumentOpen|Workbook_Open|Workbook_Activate)\b",
   )
});
static HIDDEN_PROGRAM: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::caseless(
      r"\b[\w ()-]{1,60}\.(?:exe|scr|bat|cmd|hta|vbs|vbe|js|jse|ps1|lnk|wsf|msi|dll|cpl|chm)\b",
   )
});

const MACROS_AUTO: &str = "contains macros that start by themselves when the document opens";
const MACROS: &str = "contains macros (code that runs once you allow it)";

pub struct Part<'a> {
   pub name: &'a str,
   pub text: &'a str,
}

static VBA_PROJECT: LazyLock<Pattern> = LazyLock::new(|| Pattern::caseless(r"vbaProject\.bin$"));
static RELS: LazyLock<Pattern> = LazyLock::new(|| Pattern::caseless(r"\.rels$"));
static REMOTE_TEMPLATE: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::caseless(
      r#"attachedTemplate"[^>]*Target="https?:|Target="https?:[^"]*"[^>]*attachedTemplate"#,
   )
});
static REMOTE_OBJECT: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::caseless(r#"oleObject"[^>]*TargetMode="External"|TargetMode="External"[^>]*oleObject"#)
});

pub fn check_office_zip(files: &[Part<'_>]) -> Vec<Hit> {
   let mut hits = Vec::new();
   if let Some(macros) = files.iter().find(|part| VBA_PROJECT.test(part.name)) {
      hits.push(if AUTO_MACRO.test(macros.text) {
         hit(3, MACROS_AUTO)
      } else {
         hit(2, MACROS)
      });
   }
   for rels in files.iter().filter(|part| RELS.test(part.name)) {
      if REMOTE_TEMPLATE.test(rels.text) {
         hits.push(hit(
            3,
            "loads a template from the internet when opened (a known trick to run code)",
         ));
      } else if REMOTE_OBJECT.test(rels.text) {
         hits.push(hit(
            3,
            "loads an object from the internet when opened (a known Office exploit)",
         ));
      }
   }
   hits
}

static VBA_STRINGS: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::caseless(r"_VBA_PROJECT|\bVBA\b.{0,20}\bdir\b|Attribute VB_Name"));
static EXCEL4_OPEN: LazyLock<Pattern> = LazyLock::new(|| Pattern::caseless("Auto_Open"));
static EXCEL4_CALL: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::caseless(r"\b(?:EXEC|CALL|REGISTER|URLDownloadToFile)\s*\("));

pub fn check_office_old(strings: &str) -> Vec<Hit> {
   let mut hits = Vec::new();
   if VBA_STRINGS.test(strings) {
      hits.push(if AUTO_MACRO.test(strings) {
         hit(3, MACROS_AUTO)
      } else {
         hit(2, MACROS)
      });
   }
   if EXCEL4_OPEN.test(strings) && EXCEL4_CALL.test(strings) {
      hits.push(hit(3, "contains Excel 4.0 macros that run commands"));
   }
   hits
}

static PDF_STREAM: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::new(r"\bstream\r?\n[\s\S]*?\bendstream\b"));
static PDF_FILE_NAME: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::new(r"\/U?F\s*\(([^()\\]{1,120})\)"));
static PDF_LAUNCH: LazyLock<Pattern> = LazyLock::new(|| Pattern::new(r"\/Launch\b"));
static PDF_SCRIPT: LazyLock<Pattern> = LazyLock::new(|| Pattern::new(r"\/JavaScript\b|\/JS\b"));
static PDF_OPEN_ACTION: LazyLock<Pattern> = LazyLock::new(|| Pattern::new(r"\/OpenAction\b"));
static PDF_EMBEDDED: LazyLock<Pattern> = LazyLock::new(|| Pattern::new(r"\/EmbeddedFile"));
static HARMLESS_ATTACHMENT: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::caseless(r"\.(?:xml|pdf|txt|csv)$"));

pub fn check_pdf(raw: &str) -> Vec<Hit> {
   let text = PDF_STREAM.replace_all(raw, " ");
   let mut hits = Vec::new();
   if PDF_LAUNCH.test(&text) {
      hits.push(hit(3, "can start a program when opened"));
   }
   let script = PDF_SCRIPT.test(&text);
   if script && PDF_OPEN_ACTION.test(&text) {
      hits.push(hit(3, "runs JavaScript by itself when opened"));
   } else if script {
      hits.push(hit(1, "contains JavaScript (common in fillable forms)"));
   }
   if PDF_EMBEDDED.test(&text)
      && PDF_FILE_NAME
         .all(&text, 1)
         .into_iter()
         .any(|name| HIDDEN_PROGRAM.test(name) && !HARMLESS_ATTACHMENT.test(name.trim()))
   {
      hits.push(hit(3, "has a program hidden inside"));
   }
   hits
}

static RTF_EXPLOIT: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::caseless(r"\\objupdate|\\objdata[\s\S]{0,400}(?:equation|0105000002000000)")
});
static RTF_OBJECT: LazyLock<Pattern> = LazyLock::new(|| Pattern::caseless(r"\\objdata"));

pub fn check_rtf(text: &str) -> Vec<Hit> {
   if RTF_EXPLOIT.test(text) {
      return vec![hit(
         3,
         "contains an embedded object that runs when opened (a known Office exploit)",
      )];
   }
   if RTF_OBJECT.test(text) {
      vec![hit(1, "contains an embedded object")]
   } else {
      Vec::new()
   }
}

static HTML_SCRIPT: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::caseless(r"<script\b|\bon(?:load|error|click)\s*=|javascript:"));
static HTML_BUILDS: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::caseless(r"new\s+Blob\s*\(|createObjectURL|msSaveOrOpenBlob"));
static HTML_PAYLOAD: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::new(r#"["'`][A-Za-z0-9+/=\s]{3000,}["'`]"#));
static HTML_SCRIPTED_SAVE: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::caseless(
      r"\.download\s*=[\s\S]{0,400}\.click\s*\(|\.click\s*\(\s*\)[\s\S]{0,200}revokeObjectURL|msSaveOrOpenBlob",
   )
});
static HTML_HIDDEN_CODE: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::caseless(
      r"\beval\s*\(\s*(?:atob|unescape|decodeURIComponent)\s*\(|document\.write\s*\(\s*(?:atob|unescape)\s*\(",
   )
});
static HTML_PASSWORD: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::caseless(r#"type\s*=\s*["']?password"#));

pub fn check_html(text: &str, svg: bool) -> Vec<Hit> {
   let mut hits = Vec::new();
   let script = HTML_SCRIPT.test(text);
   let builds = HTML_BUILDS.test(text);
   if script && builds && HTML_PAYLOAD.test(text) {
      hits.push(hit(
         3,
         "builds a file in your browser and downloads it (HTML smuggling)",
      ));
   } else if script && builds && HTML_SCRIPTED_SAVE.test(text) {
      hits.push(hit(1, "can save files from the page by script"));
   }
   if script && HTML_HIDDEN_CODE.test(text) {
      hits.push(hit(3, "runs hidden (encoded) code in your browser"));
   }
   if HTML_PASSWORD.test(text) {
      hits.push(hit(
         2,
         "contains a login form (fake login pages look like this)",
      ));
   }
   if svg && script {
      hits.push(hit(2, "a picture with code inside"));
   }
   hits
}

pub fn check_one_note(strings: &str) -> Vec<Hit> {
   if HIDDEN_PROGRAM.test(strings) {
      vec![hit(3, "has a program or script hidden inside the notebook")]
   } else {
      Vec::new()
   }
}

static IQY_WEB: LazyLock<Pattern> = LazyLock::new(|| Pattern::caseless(r"^\s*WEB\b"));
static IQY_TARGET: LazyLock<Pattern> = LazyLock::new(|| Pattern::caseless(r"https?:|\\\\"));
static SLK_EXEC: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::with_flags(r"(?:^|;)E(?:EXEC|CALL)\b|=\s*(?:EXEC|CALL)\s*\(", "im"));

pub fn check_excel_query(text: &str, ext: &str) -> Vec<Hit> {
   if ext == "iqy" && IQY_WEB.test(text) && IQY_TARGET.test(text) {
      return vec![hit(
         2,
         "an Excel query that loads content from the internet when opened",
      )];
   }
   if ext == "slk" && SLK_EXEC.test(text) {
      return vec![hit(3, "runs commands when opened in Excel")];
   }
   Vec::new()
}

static FOREIGN_FOLDER: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::caseless(r"\\\\[\w.-]+\\|https?:\/\/|<url>|crumb=location:\\\\"));

pub fn check_windows_link(text: &str) -> Vec<Hit> {
   if FOREIGN_FOLDER.test(text) {
      vec![hit(
         3,
         "opens a folder on a foreign computer (a way to deliver malware)",
      )]
   } else {
      Vec::new()
   }
}

static EVERY_SITE: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::new(r"^\*:\/\/\*\/|^https?:\/\/\*\/"));
static EVERY_SITE_MATCH: LazyLock<Pattern> = LazyLock::new(|| Pattern::new(r"^\*:\/\/\*\/"));
const RISKY_EXTENSION_RIGHTS: &[&str] = &[
   "debugger",
   "nativeMessaging",
   "management",
   "webRequestBlocking",
   "proxy",
   "clipboardRead",
];

pub fn check_extension_manifest(text: &str) -> Vec<Hit> {
   let Some(manifest) = Json::parse(text) else {
      return Vec::new();
   };
   let has_version = match manifest.get("manifest_version") {
      None | Some(Json::Null) => false,
      Some(Json::Bool(flag)) => *flag,
      Some(Json::Number(number)) => *number != 0.0,
      Some(Json::Text(text)) => !text.is_empty(),
      Some(_) => true,
   };
   if !has_version {
      return Vec::new();
   }
   let perms = ["permissions", "host_permissions", "optional_permissions"]
      .iter()
      .flat_map(|key| manifest.get(key).map(Json::items).unwrap_or_default())
      .map(Json::as_plain)
      .collect::<Vec<_>>();
   let everywhere = perms
      .iter()
      .any(|perm| perm == "<all_urls>" || EVERY_SITE.test(perm))
      || manifest
         .get("content_scripts")
         .map(Json::items)
         .unwrap_or_default()
         .iter()
         .any(|script| {
            script
               .get("matches")
               .map(Json::items)
               .unwrap_or_default()
               .iter()
               .filter_map(Json::text)
               .any(|pattern| pattern == "<all_urls>" || EVERY_SITE_MATCH.test(pattern))
         });
   let mut hits = Vec::new();
   if perms.iter().any(|perm| perm == "cookies") && everywhere {
      hits.push(hit(
         3,
         "a browser extension that can read your logins (cookies) on every website",
      ));
   }
   let risky = perms
      .iter()
      .filter(|perm| RISKY_EXTENSION_RIGHTS.contains(&perm.as_str()))
      .cloned()
      .collect::<Vec<_>>();
   if !risky.is_empty() {
      hits.push(Hit {
         weight: 2,
         text:   format!(
            "a browser extension with risky rights ({})",
            risky.join(", ")
         ),
      });
   }
   if hits.is_empty() && everywhere {
      hits.push(hit(1, "a browser extension that runs on every website"));
   }
   hits
}

const MIN_STRING: usize = 4;

fn printable(byte: u8) -> bool {
   (0x20..0x7f).contains(&byte) || byte == 0x09
}

pub fn extract_strings(bytes: &[u8], max: usize) -> String {
   let mut parts: Vec<String> = Vec::new();
   let mut length = 0;
   let mut start: Option<usize> = None;
   for at in 0..=bytes.len() {
      if length >= max {
         break;
      }
      if at < bytes.len() && printable(bytes[at]) {
         start.get_or_insert(at);
         continue;
      }
      if let Some(from) = start.take()
         && at - from >= MIN_STRING
      {
         let text = String::from_utf8_lossy(&bytes[from..at]).into_owned();
         length += text.len() + 1;
         parts.push(text);
      }
   }
   let mut at = 0;
   while at + 1 < bytes.len() && length < max {
      if !printable(bytes[at]) || bytes[at + 1] != 0 {
         at += 1;
         continue;
      }
      let mut end = at;
      while end + 1 < bytes.len() && printable(bytes[end]) && bytes[end + 1] == 0 {
         end += 2;
      }
      if (end - at) / 2 >= MIN_STRING {
         let text = bytes[at..end]
            .iter()
            .step_by(2)
            .map(|&byte| char::from(byte))
            .collect::<String>();
         length += text.len() + 1;
         parts.push(text);
      }
      at = end;
   }
   parts.join("\n")
}

pub fn decode_text(bytes: &[u8], max: usize) -> String {
   let utf16 = |bytes: &[u8]| {
      let units = bytes
         .chunks_exact(2)
         .take(max)
         .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
         .collect::<Vec<_>>();
      String::from_utf16_lossy(&units)
   };
   if bytes.starts_with(&[0xff, 0xfe]) {
      return utf16(&bytes[2..]);
   }
   let sample = bytes.len().min(4096);
   let zeros = (1..sample).step_by(2).filter(|&at| bytes[at] == 0).count();
   if sample > 16 && zeros > sample / 4 {
      return utf16(bytes);
   }
   String::from_utf8_lossy(&bytes[..bytes.len().min(max)]).into_owned()
}
