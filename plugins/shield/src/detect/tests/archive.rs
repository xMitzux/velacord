use crate::detect::{
   archive::{
      list_zip,
      listing,
      read_entry,
   },
   documents::{
      Part,
      check_office_zip,
   },
   files::{
      FileLevel,
      assess,
   },
};

struct Stored<'a> {
   name:      &'a str,
   data:      &'a [u8],
   encrypted: bool,
}

fn zip(files: &[Stored<'_>]) -> Vec<u8> {
   let mut out = Vec::new();
   let mut central = Vec::new();
   for file in files {
      let offset = out.len() as u32;
      let flags: u16 = u16::from(file.encrypted);
      let name = file.name.as_bytes();
      let size = file.data.len() as u32;
      out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
      out.extend_from_slice(&20u16.to_le_bytes());
      out.extend_from_slice(&flags.to_le_bytes());
      out.extend_from_slice(&0u16.to_le_bytes());
      out.extend_from_slice(&[0; 8]);
      out.extend_from_slice(&size.to_le_bytes());
      out.extend_from_slice(&size.to_le_bytes());
      out.extend_from_slice(&(name.len() as u16).to_le_bytes());
      out.extend_from_slice(&0u16.to_le_bytes());
      out.extend_from_slice(name);
      out.extend_from_slice(file.data);

      central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
      central.extend_from_slice(&20u16.to_le_bytes());
      central.extend_from_slice(&20u16.to_le_bytes());
      central.extend_from_slice(&flags.to_le_bytes());
      central.extend_from_slice(&0u16.to_le_bytes());
      central.extend_from_slice(&[0; 8]);
      central.extend_from_slice(&size.to_le_bytes());
      central.extend_from_slice(&size.to_le_bytes());
      central.extend_from_slice(&(name.len() as u16).to_le_bytes());
      central.extend_from_slice(&[0; 12]);
      central.extend_from_slice(&offset.to_le_bytes());
      central.extend_from_slice(name);
   }
   let directory_offset = out.len() as u32;
   out.extend_from_slice(&central);
   out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
   out.extend_from_slice(&[0; 4]);
   out.extend_from_slice(&(files.len() as u16).to_le_bytes());
   out.extend_from_slice(&(files.len() as u16).to_le_bytes());
   out.extend_from_slice(&(central.len() as u32).to_le_bytes());
   out.extend_from_slice(&directory_offset.to_le_bytes());
   out.extend_from_slice(&0u16.to_le_bytes());
   out
}

#[test]
fn a_zip_listing_feeds_the_archive_check() {
   let bytes = zip(&[
      Stored {
         name:      "Game/Launcher.exe",
         data:      b"not really a program",
         encrypted: false,
      },
      Stored {
         name:      "Game/readme.txt",
         data:      b"hello",
         encrypted: true,
      },
   ]);
   let (entries, incomplete) = list_zip(&bytes).unwrap_or_default();
   assert!(!incomplete);
   assert_eq!(entries.len(), 2);
   assert_eq!(entries[0].entry.name, "Game/Launcher.exe");
   assert!(entries[1].entry.encrypted);
   let result = assess(&listing(&entries, incomplete));
   assert_eq!(result.level, FileLevel::Danger);
}

#[test]
fn office_parts_are_read_from_the_zip() {
   let bytes = zip(&[
      Stored {
         name:      "[Content_Types].xml",
         data:      b"<Types/>",
         encrypted: false,
      },
      Stored {
         name:      "word/vbaProject.bin",
         data:      b"Attribute VB_Name Document_Open",
         encrypted: false,
      },
   ]);
   let (entries, _) = list_zip(&bytes).unwrap_or_default();
   let macros = read_entry(&bytes, &entries[1], 1 << 20).unwrap_or_default();
   let text = String::from_utf8_lossy(&macros);
   let hits = check_office_zip(&[Part {
      name: &entries[1].entry.name,
      text: &text,
   }]);
   assert_eq!(hits.first().map(|hit| hit.weight), Some(3));
}
