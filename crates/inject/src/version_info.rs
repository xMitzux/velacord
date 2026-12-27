#[cfg(windows)]
pub fn of(program: &std::path::Path) -> Option<Vec<u32>> {
   use std::{
      ffi::c_void,
      os::windows::ffi::OsStrExt as _,
      ptr,
   };

   #[link(name = "version")]
   unsafe extern "system" {
      fn GetFileVersionInfoSizeW(file: *const u16, unused: *mut u32) -> u32;
      fn GetFileVersionInfoW(file: *const u16, unused: u32, size: u32, block: *mut c_void) -> i32;
   }

   let mut file = program.as_os_str().encode_wide().collect::<Vec<_>>();
   file.push(0);
   let size = unsafe { GetFileVersionInfoSizeW(file.as_ptr(), ptr::null_mut()) };
   let mut block = vec![0_u8; size as usize];
   let read = unsafe { GetFileVersionInfoW(file.as_ptr(), 0, size, block.as_mut_ptr().cast()) };
   if read == 0 { None } else { parse(&block) }
}

pub fn display(version: &[u32]) -> String {
   let numbers = version.iter().map(u32::to_string);
   numbers.collect::<Vec<_>>().join(".")
}

fn parse(block: &[u8]) -> Option<Vec<u32>> {
   let whole = Entries(block)
      .next()
      .filter(|entry| entry.named("VS_VERSION_INFO"))?;
   let texts = Entries(whole.inside)
      .filter(|entry| entry.named("StringFileInfo"))
      .flat_map(|info| Entries(info.inside))
      .flat_map(|language| Entries(language.inside))
      .collect::<Vec<_>>();
   let written = |name: &str| {
      texts
         .iter()
         .filter(|entry| entry.named(name))
         .find_map(|entry| numbers(&entry.text()))
   };
   written("FileVersion")
      .or_else(|| written("ProductVersion"))
      .or_else(|| packed(whole.value))
}

fn numbers(text: &str) -> Option<Vec<u32>> {
   let version = text.split_whitespace().next()?;
   if version.contains('+') {
      return None;
   }
   version
      .split('.')
      .map(|number| number.parse().ok())
      .collect()
}

fn packed(value: &[u8]) -> Option<Vec<u32>> {
   const MARK: [u8; 4] = 0xFEEF_04BD_u32.to_le_bytes();
   let [high, low] = [value.get(8..12)?, value.get(12..16)?];
   value.starts_with(&MARK).then(|| {
      [&high[2..], &high[..2], &low[2..], &low[..2]]
         .map(|half| u32::from(u16::from_le_bytes([half[0], half[1]])))
         .to_vec()
   })
}

struct Entry<'a> {
   name:   Vec<u16>,
   value:  &'a [u8],
   inside: &'a [u8],
   after:  &'a [u8],
}

impl Entry<'_> {
   fn named(&self, name: &str) -> bool {
      String::from_utf16(&self.name).is_ok_and(|own| own.eq_ignore_ascii_case(name))
   }

   fn text(&self) -> String {
      let units = units(self.after).take_while(|&unit| unit != 0);
      String::from_utf16_lossy(&units.collect::<Vec<_>>())
   }
}

struct Entries<'a>(&'a [u8]);

impl<'a> Iterator for Entries<'a> {
   type Item = Entry<'a>;

   fn next(&mut self) -> Option<Entry<'a>> {
      let mut head = units(self.0).map(usize::from);
      let (length, size, is_text) = (head.next()?, head.next()?, head.next()? == 1);
      let own = self.0.get(..length)?;
      let name = own.get(6..)?;
      let name_length = units(name).position(|unit| unit == 0)?;
      let after = from_next_four(own, 8 + name_length * 2);
      let size = if is_text { size * 2 } else { size }.min(after.len());
      self.0 = from_next_four(self.0, length);
      Some(Entry {
         name: units(name).take(name_length).collect(),
         value: &after[..size],
         inside: from_next_four(after, size),
         after,
      })
   }
}

fn units(bytes: &[u8]) -> impl Iterator<Item = u16> {
   let (pairs, _) = bytes.as_chunks();
   pairs.iter().map(|&pair| u16::from_le_bytes(pair))
}

fn from_next_four(bytes: &[u8], at: usize) -> &[u8] {
   bytes.get(at.next_multiple_of(4)..).unwrap_or_default()
}

#[cfg(test)]
mod tests {
   use super::*;

   const NEW: &[u8] = include_bytes!("../testdata/version-2.0.100825.bin");
   const OLD: &[u8] = include_bytes!("../testdata/version-0.1.0.2498.bin");

   fn entry(name: &str, value: &[u8], text: bool, inside: &[Vec<u8>]) -> Vec<u8> {
      let size = if text { value.len() / 2 } else { value.len() };
      let mut bytes = [0, size as u16, u16::from(text)]
         .into_iter()
         .chain(name.encode_utf16())
         .chain([0])
         .flat_map(u16::to_le_bytes)
         .collect::<Vec<_>>();
      for part in std::iter::once(value).chain(inside.iter().map(Vec::as_slice)) {
         bytes.resize(bytes.len().next_multiple_of(4), 0);
         bytes.extend_from_slice(part);
      }
      let length = bytes.len() as u16;
      bytes[..2].copy_from_slice(&length.to_le_bytes());
      bytes
   }

   fn block(packed: [u16; 4], texts: &[(&str, &str)]) -> Vec<u8> {
      let mut value = [0xFEEF_04BD_u32, 0x0001_0000]
         .map(u32::to_le_bytes)
         .concat();
      for part in [packed[1], packed[0], packed[3], packed[2]] {
         value.extend(part.to_le_bytes());
      }
      value.resize(52, 0);
      let texts = texts
         .iter()
         .map(|(name, text)| {
            let text = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes);
            entry(name, &text.collect::<Vec<_>>(), true, &[])
         })
         .collect::<Vec<_>>();
      let language = entry("040904b0", &[], true, &texts);
      let info = entry("StringFileInfo", &[], true, &[language]);
      let other = entry("VarFileInfo", &[], true, &[]);
      entry("VS_VERSION_INFO", &value, false, &[other, info])
   }

   #[test]
   fn the_written_version_counts_because_the_packed_one_overflows() {
      assert_eq!(parse(NEW), Some(vec![2, 0, 100_825]));
      assert_eq!(packed(&NEW[40..92]), Some(vec![2, 0, 35_289, 0]));
      assert_eq!(parse(OLD), Some(vec![0, 1, 0, 2498]));
      assert_eq!(display(&[2, 0, 100_825]), "2.0.100825");
      assert_eq!(display(&[]), "");
   }

   #[test]
   fn takes_the_next_best_version() {
      for (texts, version) in [
         (
            &[("FileVersion", "2.0.131072"), ("ProductVersion", "3.0")][..],
            vec![2, 0, 131_072],
         ),
         (&[("ProductVersion", "3.0"), ("fileversion", "2.0")], vec![
            2, 0,
         ]),
         (
            &[("FileVersion", "dev build"), ("ProductVersion", "3.0")],
            vec![3, 0],
         ),
         (
            &[("FileVersion", "10.0.22621.1 (WinBuild.160101.0800)")],
            vec![10, 0, 22621, 1],
         ),
         (&[("CompanyName", "Discord Inc.")], vec![9, 8, 7, 6]),
         (&[("FileVersion", "2.0.+1")], vec![9, 8, 7, 6]),
         (&[("FileVersion", "2.0.")], vec![9, 8, 7, 6]),
         (&[("FileVersion", "4294967296")], vec![9, 8, 7, 6]),
         (&[("FileVersion", " ")], vec![9, 8, 7, 6]),
         (&[], vec![9, 8, 7, 6]),
      ] {
         assert_eq!(
            parse(&block([9, 8, 7, 6], texts)),
            Some(version),
            "{texts:?}"
         );
      }
      assert_eq!(parse(&entry("VS_VERSION_INFO", &[], false, &[])), None);
      assert_eq!(parse(&entry("OTHER", &[0; 52], false, &[])), None);
   }

   #[test]
   fn a_broken_block_never_panics() {
      for whole in [NEW, OLD] {
         for at in 0..whole.len() {
            let _ = parse(&whole[..at]);
            let mut broken = whole.to_vec();
            for flip in [0x01, 0x80, 0xFF] {
               broken[at] = whole[at] ^ flip;
               let _ = parse(&broken);
            }
         }
      }
      assert_eq!(parse(&[]), None);
   }

   #[cfg(windows)]
   #[test]
   fn reads_a_windows_file() {
      let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap());
      let version = of(&system.join(r"System32\kernel32.dll")).unwrap();
      assert_eq!(version.len(), 4);
      assert_eq!(version[0], 10);
      assert_eq!(of(&system.join("missing.dll")), None);
      assert_eq!(of(&system.join("win.ini")), None);
   }
}
