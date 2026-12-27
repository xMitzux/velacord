#![allow(dead_code, reason = "the library and the launcher each use half of it")]

use std::{
   collections::VecDeque,
   env,
   fs,
   path::Path,
};

const COMPANY: &str = "Velacord";
const ENGLISH: u32 = 0x0409;
const UNICODE: u32 = 0x04B0;

pub struct Details<'a> {
   library:     bool,
   file:        &'a str,
   description: &'a str,
   manifest:    Option<&'a str>,
   icon:        Option<&'a [u8]>,
}

impl<'a> Details<'a> {
   pub const fn library(file: &'a str, description: &'a str) -> Self {
      Self {
         library: true,
         file,
         description,
         manifest: None,
         icon: None,
      }
   }

   pub const fn program(file: &'a str, description: &'a str) -> Self {
      Self {
         library: false,
         file,
         description,
         manifest: None,
         icon: None,
      }
   }

   pub const fn manifest(mut self, xml: &'a str) -> Self {
      self.manifest = Some(xml);
      self
   }

   pub const fn icon(mut self, ico: &'a [u8]) -> Self {
      self.icon = Some(ico);
      self
   }

   pub fn embed(&self) {
      for source in ["build.rs", "../loader/winres.rs"] {
         println!("cargo:rerun-if-changed={source}");
      }
      if given("CARGO_CFG_TARGET_OS") != "windows" {
         return;
      }
      let entries = self.entries(&given("CARGO_PKG_VERSION"));
      let (name, bytes) = if given("CARGO_CFG_TARGET_ENV") == "msvc" {
         ("resources.res", resource_script(&entries))
      } else {
         (
            "resources.o",
            object_file(&given("CARGO_CFG_TARGET_ARCH"), &entries),
         )
      };
      let path = Path::new(&given("OUT_DIR")).join(name);
      fs::write(&path, bytes).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
      let target = if self.library { "cdylib" } else { "bins" };
      println!("cargo:rustc-link-arg-{target}={}", path.display());
   }

   pub fn entries(&self, version: &str) -> Vec<Entry> {
      let mut entries = self.icon.map(icon_entries).unwrap_or_default();
      entries.push(Entry {
         kind:  Kind::Version,
         id:    1,
         bytes: self.version(version),
      });
      if let Some(xml) = self.manifest {
         entries.push(Entry {
            kind:  Kind::Manifest,
            id:    1,
            bytes: xml.into(),
         });
      }
      entries
   }

   fn version(&self, version: &str) -> Vec<u8> {
      let mut numbers = version
         .split('.')
         .map(|part| part.parse::<u16>().unwrap_or(0));
      let numbers: [u16; 4] = std::array::from_fn(|_| numbers.next().unwrap_or(0));
      let dotted = numbers.map(|number| number.to_string()).join(".");
      let [major, minor, patch, build] = numbers;

      let mut fixed = Bytes::default();
      fixed.long(0xFEEF_04BD).long(0x0001_0000);
      for _ in ["file", "product"] {
         fixed.word(minor).word(major).word(build).word(patch);
      }
      fixed.long(0x3F).long(0).long(0x0004_0004);
      fixed
         .long(if self.library { 2 } else { 1 })
         .long(0)
         .long(0)
         .long(0);

      let mut translation = Bytes::default();
      translation.long(UNICODE << 16 | ENGLISH);

      let mut out = Bytes::default();
      out.block("VS_VERSION_INFO", Value::Binary(&fixed.0), |out| {
         out.block("StringFileInfo", Value::Nothing, |out| {
            out.block(
               &format!("{ENGLISH:04X}{UNICODE:04X}"),
               Value::Nothing,
               |out| {
                  for (key, text) in [
                     ("CompanyName", COMPANY),
                     ("FileDescription", self.description),
                     ("FileVersion", &dotted),
                     ("OriginalFilename", self.file),
                     ("ProductName", COMPANY),
                     ("ProductVersion", &dotted),
                  ] {
                     out.block(key, Value::Text(text), |_| {});
                  }
               },
            );
         });
         out.block("VarFileInfo", Value::Nothing, |out| {
            out.block("Translation", Value::Binary(&translation.0), |_| {});
         });
      });
      out.0
   }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
   Icon      = 3,
   IconGroup = 14,
   Version   = 16,
   Manifest  = 24,
}

pub struct Entry {
   kind:  Kind,
   id:    u16,
   bytes: Vec<u8>,
}

fn given(variable: &str) -> String {
   env::var(variable).unwrap_or_else(|err| panic!("{variable}: {err}"))
}

fn long(count: usize) -> u32 {
   u32::try_from(count).expect("resources stay under 4 GiB")
}

fn word(count: usize) -> u16 {
   u16::try_from(count).expect("resource blocks stay under 64 KiB")
}

enum Value<'a> {
   Nothing,
   Text(&'a str),
   Binary(&'a [u8]),
}

#[derive(Default)]
struct Bytes(Vec<u8>);

impl Bytes {
   fn word(&mut self, value: u16) -> &mut Self {
      self.raw(&value.to_le_bytes())
   }

   fn long(&mut self, value: u32) -> &mut Self {
      self.raw(&value.to_le_bytes())
   }

   fn raw(&mut self, bytes: &[u8]) -> &mut Self {
      self.0.extend_from_slice(bytes);
      self
   }

   fn wide(&mut self, text: &str) -> &mut Self {
      for unit in text.encode_utf16() {
         self.word(unit);
      }
      self.word(0)
   }

   fn align(&mut self, to: usize) -> &mut Self {
      self.0.resize(self.0.len().next_multiple_of(to), 0);
      self
   }

   fn at(&self) -> usize {
      self.0.len()
   }

   fn patch(&mut self, at: usize, bytes: &[u8]) {
      self.0[at..at + bytes.len()].copy_from_slice(bytes);
   }

   fn block(&mut self, key: &str, value: Value<'_>, inside: impl FnOnce(&mut Self)) {
      self.align(4);
      let start = self.at();
      let (units, text) = match value {
         Value::Nothing => (0, true),
         Value::Text(text) => (text.encode_utf16().count() + 1, true),
         Value::Binary(bytes) => (bytes.len(), false),
      };
      self
         .word(0)
         .word(word(units))
         .word(u16::from(text))
         .wide(key)
         .align(4);
      match value {
         Value::Nothing => {},
         Value::Text(text) => {
            self.wide(text);
         },
         Value::Binary(bytes) => {
            self.raw(bytes);
         },
      }
      inside(self);
      let length = word(self.at() - start);
      self.patch(start, &length.to_le_bytes());
   }
}

fn icon_entries(ico: &[u8]) -> Vec<Entry> {
   let (head, rest) = ico.split_at(6);
   let count = u16::from_le_bytes([head[4], head[5]]);
   let mut group = Bytes(head.to_vec());
   let mut entries: Vec<Entry> = (1..=count)
      .zip(rest.chunks_exact(16))
      .map(|(id, listed)| {
         let number = |at: usize| {
            listed[at..at + 4]
               .iter()
               .rev()
               .fold(0, |sum, byte| sum << 8 | usize::from(*byte))
         };
         let (size, offset) = (number(8), number(12));
         group.raw(&listed[..12]).word(id);
         Entry {
            kind: Kind::Icon,
            id,
            bytes: ico[offset..offset + size].to_vec(),
         }
      })
      .collect();
   entries.push(Entry {
      kind:  Kind::IconGroup,
      id:    1,
      bytes: group.0,
   });
   entries
}

pub fn resource_script(entries: &[Entry]) -> Vec<u8> {
   const HEADER: u32 = 32;
   const MOVEABLE_PURE: u32 = 0x30;
   let numbered = |number: u16| u32::from(number) << 16 | 0xFFFF;
   let mut out = Bytes::default();
   out.long(0)
      .long(HEADER)
      .long(numbered(0))
      .long(numbered(0))
      .raw(&[0; 16]);
   for entry in entries {
      out.long(long(entry.bytes.len())).long(HEADER);
      out.long(numbered(entry.kind as u16))
         .long(numbered(entry.id));
      out.long(0)
         .long(ENGLISH << 16 | MOVEABLE_PURE)
         .long(0)
         .long(0);
      out.raw(&entry.bytes).align(4);
   }
   out.0
}

enum Node<'a> {
   Folder(Vec<(u32, Node<'a>)>),
   File(&'a [u8]),
}

fn tree(entries: &[Entry]) -> Node<'_> {
   Node::Folder(
      entries
         .chunk_by(|left, right| left.kind == right.kind)
         .map(|same| {
            let ids = same
               .iter()
               .map(|entry| {
                  let language = Node::Folder(vec![(ENGLISH, Node::File(&entry.bytes))]);
                  (u32::from(entry.id), language)
               })
               .collect();
            (same[0].kind as u32, Node::Folder(ids))
         })
         .collect(),
   )
}

fn section(root: Node<'_>) -> (Vec<u8>, Vec<usize>) {
   const FOLDER: u32 = 1 << 31;
   let mut out = Bytes::default();
   let mut files = Vec::new();
   let mut waiting = VecDeque::from([(None, root)]);
   while let Some((link, node)) = waiting.pop_front() {
      let here = long(out.at());
      match node {
         Node::Folder(children) => {
            if let Some(link) = link {
               out.patch(link, &(here | FOLDER).to_le_bytes());
            }
            out.raw(&[0; 14]).word(word(children.len()));
            for (id, child) in children {
               out.long(id);
               waiting.push_back((Some(out.at()), child));
               out.long(0);
            }
         },
         Node::File(bytes) => {
            if let Some(link) = link {
               out.patch(link, &here.to_le_bytes());
            }
            files.push((out.at(), bytes));
            out.long(0).long(long(bytes.len())).long(0).long(0);
         },
      }
   }
   for &(pointer, bytes) in &files {
      let here = long(out.at());
      out.patch(pointer, &here.to_le_bytes());
      out.raw(bytes).align(8);
   }
   (
      out.0,
      files.into_iter().map(|(pointer, _)| pointer).collect(),
   )
}

pub fn object_file(arch: &str, entries: &[Entry]) -> Vec<u8> {
   const NAME: &[u8; 8] = b".rsrc\0\0\0";
   const HEADERS: usize = 60;
   const RELOCATION: usize = 10;
   const READABLE_DATA: u32 = 0x4000_0040;
   const STATIC_SYMBOL: u8 = 3;
   let (machine, image_relative) = match arch {
      "x86" => (0x014C, 7),
      "x86_64" => (0x8664, 3),
      "aarch64" => (0xAA64, 2),
      other => panic!("resources for {other} are unknown"),
   };
   let (body, pointers) = section(tree(entries));
   let relocations = HEADERS + body.len();
   let symbols = relocations + pointers.len() * RELOCATION;

   let mut out = Bytes::default();
   out.word(machine).word(1).long(0);
   out.long(long(symbols)).long(1).word(0).word(0);
   out.raw(NAME).long(0).long(0).long(long(body.len()));
   out.long(long(HEADERS)).long(long(relocations)).long(0);
   out.word(word(pointers.len())).word(0).long(READABLE_DATA);
   out.raw(&body);
   for pointer in pointers {
      out.long(long(pointer)).long(0).word(image_relative);
   }
   out.raw(NAME)
      .long(0)
      .word(1)
      .word(0)
      .raw(&[STATIC_SYMBOL, 0]);
   out.long(4);
   out.0
}
