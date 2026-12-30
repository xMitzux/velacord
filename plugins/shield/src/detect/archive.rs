use super::files::{
   Entry,
   Listing,
};

pub const TAIL_BYTES: u64 = 65_557;
pub const ENTRIES_AT_MOST: usize = 5000;

const END_SIGNATURE: u32 = 0x0605_4b50;
const END64_LOCATOR: u32 = 0x0706_4b50;
const END64_SIGNATURE: u32 = 0x0606_4b50;
const CENTRAL_SIGNATURE: u32 = 0x0201_4b50;
const LOCAL_SIGNATURE: u32 = 0x0403_4b50;

fn two_bytes_at(bytes: &[u8], at: usize) -> Option<u16> {
   Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn four_bytes_at(bytes: &[u8], at: usize) -> Option<u32> {
   Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
   Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Directory {
   pub offset:  u64,
   pub size:    u64,
   pub entries: u64,
}

pub fn find_directory(tail: &[u8], tail_start: u64) -> Option<Directory> {
   if tail.len() < 22 {
      return None;
   }
   let end = (0..=tail.len() - 22)
      .rev()
      .find(|&at| four_bytes_at(tail, at) == Some(END_SIGNATURE))?;
   let mut directory = Directory {
      entries: u64::from(two_bytes_at(tail, end + 10)?),
      size:    u64::from(four_bytes_at(tail, end + 12)?),
      offset:  u64::from(four_bytes_at(tail, end + 16)?),
   };
   let zip64 = directory.entries == 0xFFFF
      || directory.size == 0xFFFF_FFFF
      || directory.offset == 0xFFFF_FFFF;
   if zip64
      && end >= 20
      && four_bytes_at(tail, end - 20) == Some(END64_LOCATOR)
      && let Some(record) = u64_at(tail, end - 12)
      && let Some(local) = record.checked_sub(tail_start)
      && let Ok(local) = usize::try_from(local)
      && four_bytes_at(tail, local) == Some(END64_SIGNATURE)
   {
      directory = Directory {
         entries: u64_at(tail, local + 32)?,
         size:    u64_at(tail, local + 40)?,
         offset:  u64_at(tail, local + 48)?,
      };
   }
   Some(directory)
}

#[derive(Clone, Debug)]
pub struct ZipEntry {
   pub entry:        Entry,
   pub method:       u16,
   pub packed_size:  u64,
   pub size:         u64,
   pub local_offset: u64,
}

fn zip64_sizes(
   extra: &[u8],
   entry: &mut ZipEntry,
   raw_size: u32,
   raw_packed: u32,
   raw_offset: u32,
) {
   let mut at = 0;
   while at + 4 <= extra.len() {
      let (Some(id), Some(length)) = (two_bytes_at(extra, at), two_bytes_at(extra, at + 2)) else {
         return;
      };
      let body = at + 4;
      if id == 1 {
         let mut field = body;
         if raw_size == 0xFFFF_FFFF {
            if let Some(value) = u64_at(extra, field) {
               entry.size = value;
            }
            field += 8;
         }
         if raw_packed == 0xFFFF_FFFF {
            if let Some(value) = u64_at(extra, field) {
               entry.packed_size = value;
            }
            field += 8;
         }
         if raw_offset == 0xFFFF_FFFF
            && let Some(value) = u64_at(extra, field)
         {
            entry.local_offset = value;
         }
         return;
      }
      at = body + usize::from(length);
   }
}

pub fn read_directory(bytes: &[u8], expected: u64) -> (Vec<ZipEntry>, bool) {
   let mut entries = Vec::new();
   let mut at = 0;
   let wanted = usize::try_from(expected).unwrap_or(usize::MAX);
   while entries.len() < wanted.min(ENTRIES_AT_MOST) {
      if four_bytes_at(bytes, at) != Some(CENTRAL_SIGNATURE) {
         break;
      }
      let (Some(flags), Some(method), Some(raw_packed), Some(raw_size)) = (
         two_bytes_at(bytes, at + 8),
         two_bytes_at(bytes, at + 10),
         four_bytes_at(bytes, at + 20),
         four_bytes_at(bytes, at + 24),
      ) else {
         break;
      };
      let (Some(name_length), Some(extra_length), Some(comment_length), Some(raw_offset)) = (
         two_bytes_at(bytes, at + 28),
         two_bytes_at(bytes, at + 30),
         two_bytes_at(bytes, at + 32),
         four_bytes_at(bytes, at + 42),
      ) else {
         break;
      };
      let name_start = at + 46;
      let name_end = name_start + usize::from(name_length);
      let extra_end = name_end + usize::from(extra_length);
      let (Some(name), Some(extra)) = (
         bytes.get(name_start..name_end),
         bytes.get(name_end..extra_end),
      ) else {
         break;
      };
      let name = String::from_utf8_lossy(name).replace('\\', "/");
      let mut entry = ZipEntry {
         entry: Entry {
            dir: name.ends_with('/'),
            encrypted: flags & 1 == 1,
            name,
         },
         method,
         packed_size: u64::from(raw_packed),
         size: u64::from(raw_size),
         local_offset: u64::from(raw_offset),
      };
      zip64_sizes(extra, &mut entry, raw_size, raw_packed, raw_offset);
      entries.push(entry);
      at = extra_end + usize::from(comment_length);
   }
   let incomplete = (entries.len() as u64) < expected;
   (entries, incomplete)
}

pub fn listing(entries: &[ZipEntry], incomplete: bool) -> Listing {
   Listing {
      seven_zip: false,
      names_hidden: false,
      incomplete,
      entries: entries.iter().map(|entry| entry.entry.clone()).collect(),
   }
}

pub fn list_zip(whole: &[u8]) -> Option<(Vec<ZipEntry>, bool)> {
   let tail_start = whole
      .len()
      .saturating_sub(usize::try_from(TAIL_BYTES).ok()?);
   let directory = find_directory(&whole[tail_start..], tail_start as u64)?;
   let start = usize::try_from(directory.offset).ok()?;
   let end = start.checked_add(usize::try_from(directory.size).ok()?)?;
   let bytes = whole.get(start..end.min(whole.len()))?;
   Some(read_directory(bytes, directory.entries))
}

pub fn read_entry(whole: &[u8], entry: &ZipEntry, limit: usize) -> Option<Vec<u8>> {
   if entry.entry.encrypted || entry.size > limit as u64 {
      return None;
   }
   let local = usize::try_from(entry.local_offset).ok()?;
   if four_bytes_at(whole, local) != Some(LOCAL_SIGNATURE) {
      return None;
   }
   let data = local
      + 30
      + usize::from(two_bytes_at(whole, local + 26)?)
      + usize::from(two_bytes_at(whole, local + 28)?);
   let packed = whole.get(data..data.checked_add(usize::try_from(entry.packed_size).ok()?)?)?;
   match entry.method {
      0 => Some(packed.to_vec()),
      8 => miniz_oxide::inflate::decompress_to_vec_with_limit(packed, limit).ok(),
      _ => None,
   }
}
