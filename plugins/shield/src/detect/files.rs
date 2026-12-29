use std::sync::LazyLock;

use super::{
   pattern::Pattern,
   rules::{
      DISGUISE,
      HIDDEN_DIRECTION,
      extension_of,
   },
};

const INSPECTABLE: &[&str] = &[
   "exe", "scr", "com", "pif", "cpl", "dll", "msi", "bat", "cmd", "ps1", "psm1", "vbs", "vbe",
   "js", "jse", "wsf", "wsh", "hta", "py", "pyw", "reg", "url", "scf", "inf", "lnk", "jar", "asar",
   "chm", "xll",
];
const PROGRAMS: &[&str] = &[
   "exe",
   "scr",
   "bat",
   "cmd",
   "com",
   "msi",
   "msix",
   "ps1",
   "vbs",
   "vbe",
   "js",
   "jse",
   "wsf",
   "wsh",
   "hta",
   "lnk",
   "pif",
   "reg",
   "cpl",
   "jar",
   "dll",
   "scf",
   "url",
   "inf",
   "application",
   "gadget",
   "msc",
   "apk",
   "chm",
   "xll",
   "appx",
   "appxbundle",
   "msixbundle",
];
const ARCHIVES: &[&str] = &[
   "zip", "rar", "7z", "tar", "gz", "tgz", "cab", "iso", "img", "vhd", "vhdx",
];
const WEB_PAGES: &[&str] = &["html", "htm", "xhtml"];
const DOCUMENTS: &[&str] = &[
   "doc", "dot", "docm", "dotm", "docx", "xls", "xlsm", "xlsb", "xlsx", "ppt", "pptm", "pptx",
   "rtf", "pdf", "html", "htm", "svg", "one", "iqy", "slk", "crx",
];
const LOOKS_HARMLESS: &[&str] = &[
   "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "heic", "mp4", "mov", "webm", "mkv", "avi",
   "mp3", "wav", "ogg", "flac", "m4a", "pdf", "txt", "doc", "docx", "xls", "xlsx", "ppt", "pptx",
   "odt",
];
const OFFICE_ZIP: &[&str] = &["docx", "xlsx", "pptx", "odt"];
const OLD_OFFICE: &[&str] = &["doc", "xls", "ppt"];

pub static MS_LINK: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::caseless(r"\.(?:library|search|searchconnector|settingcontent)-ms\s*$")
});
static CODE_FILES: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::caseless(r"(?:^|\/)(?:package|manifest)\.json$|\.plugin\.js$"));
static SCRIPT_START: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::new("^(?:@echo|#!|<script|<html|<!doctype|<svg|<hta)"));

fn ext_in(name: &str, list: &[&str]) -> bool {
   list.contains(&extension_of(name).as_str())
}

pub fn is_program(name: &str) -> bool {
   ext_in(name, PROGRAMS) || MS_LINK.test(name)
}

pub fn is_archive(name: &str) -> bool {
   ext_in(name, ARCHIVES)
}

pub fn is_inspectable(name: &str) -> bool {
   ext_in(name, INSPECTABLE)
      || ext_in(name, DOCUMENTS)
      || MS_LINK.test(name)
      || CODE_FILES.test(name)
}

pub fn is_quiet_when_clean(name: &str) -> bool {
   ext_in(name, DOCUMENTS)
}

pub fn looks_harmless(name: &str) -> bool {
   ext_in(name, LOOKS_HARMLESS)
}

pub fn latin1(bytes: &[u8]) -> String {
   bytes.iter().map(|&byte| char::from(byte)).collect()
}

pub fn disguised_as(filename: &str, head: &[u8]) -> Option<&'static str> {
   let ext = extension_of(filename);
   if !LOOKS_HARMLESS.contains(&ext.as_str()) {
      return None;
   }
   let starts = |prefix: &[u8]| head.starts_with(prefix);
   let lowered = latin1(&head[..head.len().min(16)]).to_lowercase();
   let text = lowered.strip_prefix("ï»¿").unwrap_or(&lowered);
   if starts(&[0x4d, 0x5a]) {
      return Some("a Windows program");
   }
   if starts(&[0x7f, 0x45, 0x4c, 0x46]) {
      return Some("a Linux program");
   }
   if starts(&[0x52, 0x61, 0x72, 0x21]) {
      return Some("a RAR archive");
   }
   if starts(&[0x37, 0x7a, 0xbc, 0xaf]) {
      return Some("a 7z archive");
   }
   if starts(&[0x50, 0x4b, 0x03, 0x04])
      && !OFFICE_ZIP.contains(&ext.as_str())
      && !OLD_OFFICE.contains(&ext.as_str())
   {
      return Some("a ZIP archive");
   }
   if starts(&[0x4d, 0x53, 0x43, 0x46]) {
      return Some("a CAB archive");
   }
   if ext != "txt" && !OLD_OFFICE.contains(&ext.as_str()) && SCRIPT_START.test(text.trim_start()) {
      return Some("a script or web page");
   }
   if starts(&[0x4c, 0x00, 0x00, 0x00]) {
      return Some("a Windows shortcut");
   }
   None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileLevel {
   Ok,
   Unknown,
   Warn,
   Danger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteLevel {
   Danger,
   Warn,
   Info,
}

#[derive(Clone, Debug)]
pub struct FileFinding {
   pub level: NoteLevel,
   pub text:  String,
}

#[derive(Clone, Debug)]
pub struct Entry {
   pub name:      String,
   pub dir:       bool,
   pub encrypted: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Listing {
   pub seven_zip:    bool,
   pub names_hidden: bool,
   pub incomplete:   bool,
   pub entries:      Vec<Entry>,
}

#[derive(Clone, Debug)]
pub struct ArchiveAssessment {
   pub level:    FileLevel,
   pub findings: Vec<FileFinding>,
}

fn base_name(path: &str) -> &str {
   path.rsplit('/').next().unwrap_or(path)
}

fn list(entries: &[&Entry]) -> String {
   const MAX: usize = 4;
   let names = entries
      .iter()
      .take(MAX)
      .map(|entry| base_name(&entry.name))
      .collect::<Vec<_>>()
      .join(", ");
   if entries.len() > MAX {
      format!("{names} and {} more", entries.len() - MAX)
   } else {
      names
   }
}

pub fn assess(listing: &Listing) -> ArchiveAssessment {
   let mut findings = Vec::new();
   let files = listing
      .entries
      .iter()
      .filter(|entry| !entry.dir)
      .collect::<Vec<_>>();
   let mut level = FileLevel::Ok;
   let mut raise = |to: FileLevel| level = level.max(to);
   let finding = |level, text: String| FileFinding { level, text };

   if listing.names_hidden {
      raise(FileLevel::Warn);
      findings.push(finding(
         NoteLevel::Warn,
         "The file names are encrypted: you can't see what's inside without the password. Scammers do this to hide programs from you and from virus scanners.".to_owned(),
      ));
   } else if listing.seven_zip || (listing.incomplete && files.is_empty()) {
      raise(FileLevel::Unknown);
      findings.push(finding(
         NoteLevel::Info,
         if listing.seven_zip {
            "7z archives can't be looked into here.".to_owned()
         } else {
            "Couldn't read what's inside (damaged or unusual archive).".to_owned()
         },
      ));
   }

   let disguised = files
      .iter()
      .copied()
      .filter(|entry| {
         HIDDEN_DIRECTION.test(&entry.name)
            || (is_program(&entry.name) && DISGUISE.test(base_name(&entry.name)))
      })
      .collect::<Vec<_>>();
   let website = files.iter().any(|entry| ext_in(&entry.name, WEB_PAGES));
   let web_scripts = if website {
      files
         .iter()
         .copied()
         .filter(|entry| {
            extension_of(&entry.name) == "js" && !disguised.iter().any(|d| std::ptr::eq(*d, *entry))
         })
         .collect::<Vec<_>>()
   } else {
      Vec::new()
   };
   let programs = files
      .iter()
      .copied()
      .filter(|entry| {
         is_program(&entry.name) && !web_scripts.iter().any(|w| std::ptr::eq(*w, *entry))
      })
      .collect::<Vec<_>>();

   if !disguised.is_empty() {
      raise(FileLevel::Danger);
      findings.push(finding(
         NoteLevel::Danger,
         format!(
            "Disguised as a picture or document but really a program: {}",
            list(&disguised)
         ),
      ));
   }

   let plain_programs = programs
      .iter()
      .copied()
      .filter(|entry| !disguised.iter().any(|d| std::ptr::eq(*d, *entry)))
      .collect::<Vec<_>>();
   if !plain_programs.is_empty() {
      raise(FileLevel::Danger);
      findings.push(finding(
         NoteLevel::Danger,
         format!(
            "Contains programs: {}. \"Test my game\" programs are the most common way Discord accounts get stolen.",
            list(&plain_programs)
         ),
      ));
   }

   let encrypted = files
      .iter()
      .copied()
      .filter(|entry| entry.encrypted)
      .collect::<Vec<_>>();
   if !encrypted.is_empty() {
      let has_program = encrypted.iter().any(|entry| {
         programs
            .iter()
            .any(|program| std::ptr::eq(*program, *entry))
      });
      raise(if has_program {
         FileLevel::Danger
      } else {
         FileLevel::Warn
      });
      let how_many = if encrypted.len() == files.len() {
         "Everything".to_owned()
      } else {
         format!("{} of {} files", encrypted.len(), files.len())
      };
      findings.push(finding(
         NoteLevel::Warn,
         format!("{how_many} password-protected: virus scanners can't look inside."),
      ));
   }

   let nested = files
      .iter()
      .copied()
      .filter(|entry| is_archive(&entry.name))
      .collect::<Vec<_>>();
   if !nested.is_empty() {
      raise(FileLevel::Warn);
      findings.push(finding(
         NoteLevel::Warn,
         format!(
            "Contains another archive ({}): a common trick to get past scanners.",
            list(&nested)
         ),
      ));
   }

   if listing.incomplete && !files.is_empty() {
      findings.push(finding(
         NoteLevel::Info,
         format!("Only the first {} files could be checked.", files.len()),
      ));
   }

   if level == FileLevel::Ok {
      let noun = if files.len() == 1 { "file" } else { "files" };
      findings.push(finding(
         NoteLevel::Info,
         format!("{} {noun}, no programs inside.", files.len()),
      ));
   }

   if !web_scripts.is_empty() {
      findings.push(finding(
         NoteLevel::Info,
         format!(
            "Website scripts: {}. Fine in a browser, but don't double-click them: Windows runs .js files as programs.",
            list(&web_scripts)
         ),
      ));
   }

   ArchiveAssessment { level, findings }
}
