use std::{
   fs,
   path::Path,
};

const MOST: usize = 8 << 20;
const GOOGLE_CSS: &str = "https://fonts.googleapis.com/css?family=";
const GOOGLE_FILES: &str = "https://fonts.gstatic.com/";
const HOW: &str = "Paste a Google Fonts link or a font name, like Ubuntu. A link to a .ttf or \
                   .otf file works too.";

#[derive(Debug, PartialEq, Eq)]
enum Source {
   Google(String),
   File(String),
}

#[derive(Debug, PartialEq, Eq)]
struct Face {
   family: String,
   style:  String,
   url:    String,
}

struct Font {
   family: String,
   style:  String,
   bytes:  Vec<u8>,
}

pub fn add(into: &Path, link: &str) -> Result<String, String> {
   let fonts = match source(link)? {
      Source::Google(name) => google(&name)?,
      Source::File(url) => vec![file(&url)?],
   };
   fs::create_dir_all(into).map_err(|err| format!("{}: {err}", into.display()))?;
   let family = fonts[0].family.clone();
   for font in &fonts {
      let name = format!("{} {}", font.family, font.style);
      let path = into.join(format!("{}.{}", file_name(&name), extension(&font.bytes)));
      if !path.exists() {
         fs::write(&path, &font.bytes).map_err(|err| format!("{}: {err}", path.display()))?;
      }
      register(&name, &path)?;
   }
   log::info!(
      "fonts: added {family} ({} styles) from {}",
      fonts.len(),
      link.trim()
   );
   Ok(family)
}

#[cfg(windows)]
fn register(name: &str, path: &Path) -> Result<(), String> {
   phoenix_ui_desktop::add_user_font(name, path).map_err(|err| err.to_string())
}

#[cfg(not(windows))]
fn register(_name: &str, _path: &Path) -> Result<(), String> {
   Err("Adding fonts from a link works on Windows only for now.".to_owned())
}

fn source(link: &str) -> Result<Source, String> {
   let link = link.trim();
   let lower = link.to_ascii_lowercase();
   let Some(rest) = lower
      .strip_prefix("https://")
      .or_else(|| lower.strip_prefix("http://"))
   else {
      return family(link);
   };
   let rest = &link[link.len() - rest.len()..];
   let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
   let host = host.to_ascii_lowercase();
   let bare = path.split(['?', '#']).next().unwrap_or_default();
   if host == "fonts.google.com" {
      if let Some(name) = bare.strip_prefix("specimen/") {
         return family(name.split('/').next().unwrap_or_default());
      }
      if let Some(name) = query(path, "query") {
         return family(&name);
      }
   }
   if host == "fonts.googleapis.com"
      && let Some(name) = query(path, "family")
   {
      return family(name.split([':', '|']).next().unwrap_or_default());
   }
   let ext = bare.to_ascii_lowercase();
   if lower.starts_with("https://") && (ext.ends_with(".ttf") || ext.ends_with(".otf")) {
      return Ok(Source::File(link.to_owned()));
   }
   Err(HOW.to_owned())
}

fn query(path: &str, key: &str) -> Option<String> {
   let (_, query) = path.split_once('?')?;
   let mut pairs = query.split('#').next()?.split('&');
   let value = pairs.find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))?;
   Some(decode(value))
}

fn decode(text: &str) -> String {
   let spaced = text.replace('+', " ");
   let mut parts = spaced.split('%');
   let mut out = parts.next().unwrap_or_default().as_bytes().to_vec();
   for part in parts {
      let byte = part
         .get(..2)
         .and_then(|hex| u8::from_str_radix(hex, 16).ok());
      out.push(byte.unwrap_or(b'%'));
      out.extend_from_slice(byte.map_or(part, |_| &part[2..]).as_bytes());
   }
   String::from_utf8_lossy(&out).into_owned()
}

fn family(raw: &str) -> Result<Source, String> {
   let name = decode(raw).split_whitespace().collect::<Vec<_>>().join(" ");
   if name.is_empty()
      || name.len() > 64
      || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ')
   {
      return Err(HOW.to_owned());
   }
   Ok(Source::Google(name))
}

fn google(name: &str) -> Result<Vec<Font>, String> {
   let url = format!(
      "{GOOGLE_CSS}{}:400,400italic,700,700italic",
      name.replace(' ', "+")
   );
   let css = fetch(&url).map_err(|err| {
      if err.contains("HTTP 400") {
         format!("Google Fonts has no font called {name}. Check the name and try again.")
      } else {
         err
      }
   })?;
   let faces = faces(&String::from_utf8_lossy(&css));
   if faces.is_empty() {
      return Err(format!("Google Fonts sent no font files for {name}."));
   }
   faces
      .into_iter()
      .map(|face| {
         let bytes = fetch(&face.url)?;
         check(&bytes)?;
         let family = names(&bytes).map_or(face.family, |(family, _)| family);
         Ok(Font {
            family,
            style: face.style,
            bytes,
         })
      })
      .collect()
}

fn file(url: &str) -> Result<Font, String> {
   let bytes = fetch(url)?;
   check(&bytes)?;
   let (family, style) =
      names(&bytes).ok_or_else(|| "This file has no font name in it.".to_owned())?;
   Ok(Font {
      family,
      style,
      bytes,
   })
}

fn fetch(url: &str) -> Result<Vec<u8>, String> {
   let bytes = phoenix_runtime::fetch::get_using(url, vec![(
      "User-Agent".to_owned(),
      "Velacord".to_owned(),
   )])
   .map_err(|err| err.to_string())?;
   if bytes.len() > MOST {
      return Err(format!("{url}: the font is larger than 8 MB"));
   }
   Ok(bytes)
}

fn check(bytes: &[u8]) -> Result<(), String> {
   match bytes.get(..4) {
      Some([0, 1, 0, 0] | b"OTTO" | b"true") => Ok(()),
      _ => Err("That link does not lead to a .ttf or .otf font.".to_owned()),
   }
}

fn extension(bytes: &[u8]) -> &'static str {
   if bytes.starts_with(b"OTTO") {
      "otf"
   } else {
      "ttf"
   }
}

fn file_name(name: &str) -> String {
   name
      .chars()
      .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
      .collect()
}

fn faces(css: &str) -> Vec<Face> {
   let mut out = Vec::new();
   for block in css.split("@font-face").skip(1) {
      let block = block.split('}').next().unwrap_or_default();
      let value = |key: &str| {
         block
            .lines()
            .filter_map(|line| line.trim().strip_prefix(key))
            .filter_map(|rest| rest.trim_start().strip_prefix(':'))
            .map(|rest| rest.trim().trim_end_matches(';').trim().to_owned())
            .next()
      };
      let Some(src) = value("src") else { continue };
      if !(src.contains("format('truetype')") || src.contains("format('opentype')")) {
         continue;
      }
      let Some(url) = src
         .strip_prefix("url(")
         .and_then(|rest| rest.split(')').next())
         .filter(|url| url.starts_with(GOOGLE_FILES))
      else {
         continue;
      };
      let family = value("font-family").unwrap_or_default();
      let family = family.trim_matches(['\'', '"']).to_owned();
      let italic = value("font-style").is_some_and(|style| style == "italic");
      let weight = value("font-weight").unwrap_or_else(|| "400".to_owned());
      let style = match (weight.as_str(), italic) {
         ("400", false) => "Regular".to_owned(),
         ("400", true) => "Italic".to_owned(),
         ("700", false) => "Bold".to_owned(),
         ("700", true) => "Bold Italic".to_owned(),
         (weight, false) => format!("W{weight}"),
         (weight, true) => format!("W{weight} Italic"),
      };
      if family.is_empty() || out.iter().any(|face: &Face| face.style == style) {
         continue;
      }
      out.push(Face {
         family,
         style,
         url: url.to_owned(),
      });
   }
   out
}

fn names(data: &[u8]) -> Option<(String, String)> {
   let u16_at = |at: usize| {
      data
         .get(at..at + 2)
         .map(|b| u16::from_be_bytes([b[0], b[1]]))
   };
   let u32_at = |at: usize| {
      data
         .get(at..at + 4)
         .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
   };
   let table = (0..usize::from(u16_at(4)?))
      .map(|i| 12 + 16 * i)
      .find(|&record| data.get(record..record + 4) == Some(b"name"))?;
   let table = u32_at(table + 8)? as usize;
   let count = usize::from(u16_at(table + 2)?);
   let strings = table + usize::from(u16_at(table + 4)?);
   let mut found: Vec<(u16, u8, String)> = Vec::new();
   for i in 0..count {
      let record = table + 6 + 12 * i;
      let (platform, language, id) = (u16_at(record)?, u16_at(record + 4)?, u16_at(record + 6)?);
      if !matches!(id, 1 | 2 | 16 | 17) {
         continue;
      }
      let start = strings + usize::from(u16_at(record + 10)?);
      let Some(raw) = data.get(start..start + usize::from(u16_at(record + 8)?)) else {
         continue;
      };
      let (rank, text) = match platform {
         3 => {
            let units: Vec<u16> = raw
               .chunks_exact(2)
               .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
               .collect();
            (
               if language == 0x409 { 0 } else { 1 },
               String::from_utf16_lossy(&units),
            )
         },
         1 => (2, raw.iter().map(|&b| char::from(b)).collect()),
         _ => continue,
      };
      let text = text.trim().to_owned();
      if !text.is_empty() {
         found.push((id, rank, text));
      }
   }
   let best = |ids: [u16; 2]| {
      ids.iter().find_map(|&id| {
         found
            .iter()
            .filter(|(found_id, ..)| *found_id == id)
            .min_by_key(|(_, rank, _)| *rank)
            .map(|(.., text)| text.clone())
      })
   };
   Some((
      best([16, 1])?,
      best([17, 2]).unwrap_or_else(|| "Regular".to_owned()),
   ))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn reads_links_and_names() {
      let google = |name: &str| Ok(Source::Google(name.to_owned()));
      assert_eq!(source("Ubuntu"), google("Ubuntu"));
      assert_eq!(source("  ubuntu   mono "), google("ubuntu mono"));
      assert_eq!(
         source("https://fonts.google.com/specimen/Ubuntu+Mono"),
         google("Ubuntu Mono")
      );
      assert_eq!(
         source("https://fonts.google.com/specimen/Ubuntu+Mono?query=ubuntu#about"),
         google("Ubuntu Mono")
      );
      assert_eq!(
         source("https://fonts.googleapis.com/css2?family=Ubuntu+Mono:wght@400;700&display=swap"),
         google("Ubuntu Mono")
      );
      assert_eq!(
         source("https://fonts.googleapis.com/css?family=Open%20Sans"),
         google("Open Sans")
      );
      assert_eq!(
         source("https://fonts.google.com/?query=Inter"),
         google("Inter")
      );
      assert_eq!(
         source("https://example.com/f/My.TTF"),
         Ok(Source::File("https://example.com/f/My.TTF".to_owned()))
      );
      assert!(source("http://example.com/f/My.ttf").is_err());
      assert!(source("https://example.com/page").is_err());
      assert!(source("").is_err());
      assert!(source("Ubuntu; drop").is_err());
      assert!(source("a/b").is_err());
   }

   #[test]
   fn a_broken_escape_stays_as_it_is_written() {
      for (written, read) in [
         ("Fira%20Code", "Fira Code"),
         ("Fira+Code", "Fira Code"),
         ("C%2B%2B", "C++"),
         ("100%", "100%"),
         ("%4%41", "%4A"),
         ("%%41", "%A"),
         ("%C3%A4", "\u{e4}"),
         ("%\u{e4}", "%\u{e4}"),
      ] {
         assert_eq!(decode(written), read, "{written}");
      }
   }

   #[test]
   fn each_style_of_a_family_comes_once_and_only_from_google() {
      let google = |file: &str| format!("https://fonts.gstatic.com/s/lora/{file}");
      let css = |style: &str, weight: &str, url: &str, format: &str| {
         format!(
            "@font-face {{\n  font-family: \"Lora\";\n  font-style: {style};\n  font-weight: \
             {weight};\n  src: url({url}) format('{format}');\n}}\n"
         )
      };
      let sheet = [
         css("normal", "400", "https://fonts.example/1.ttf", "truetype"),
         css("normal", "400", &google("2.woff2"), "woff2"),
         css("normal", "400", &google("3.ttf"), "truetype"),
         css("normal", "400", &google("4.ttf"), "truetype"),
         css("italic", "700", &google("5.otf"), "opentype"),
         css("normal", "550", &google("6.ttf"), "truetype"),
      ];
      let found = faces(&sheet.concat());
      assert!(found.iter().all(|face| face.family == "Lora"));
      let found = found.into_iter().map(|face| (face.style, face.url));
      let expected = [
         ("Regular", "3.ttf"),
         ("Bold Italic", "5.otf"),
         ("W550", "6.ttf"),
      ];
      let expected = expected.map(|(style, file)| (style.to_owned(), google(file)));
      assert_eq!(found.collect::<Vec<_>>(), expected);
   }

   #[test]
   fn rejects_what_is_not_a_font() {
      assert!(check(b"<html>").is_err());
      assert!(check(&[0, 1, 0, 0, 9]).is_ok());
      assert!(check(b"OTTO....").is_ok());
      assert_eq!(names(b"short"), None);
      assert_eq!(names(&[0u8; 64]), None);
   }

   #[cfg(windows)]
   #[test]
   fn reads_the_name_of_a_real_font() {
      let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_owned());
      let bytes = fs::read(Path::new(&windir).join(r"Fonts\arial.ttf")).unwrap();
      assert!(check(&bytes).is_ok());
      assert_eq!(
         names(&bytes),
         Some(("Arial".to_owned(), "Regular".to_owned()))
      );
      let bold = fs::read(Path::new(&windir).join(r"Fonts\arialbd.ttf")).unwrap();
      assert_eq!(names(&bold), Some(("Arial".to_owned(), "Bold".to_owned())));
   }
}
