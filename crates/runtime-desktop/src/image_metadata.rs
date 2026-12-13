use std::{
   sync::atomic::{
      AtomicBool,
      AtomicUsize,
      Ordering,
   },
   thread,
   time::Duration,
};

const UPLOAD_HOST: &str = "discord-attachments-uploads";
const ANNOUNCE_AFTER: Duration = Duration::from_millis(1500);
const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const PNG_DROPPED: [&[u8; 4]; 5] = [b"tEXt", b"zTXt", b"iTXt", b"eXIf", b"tIME"];
const PNG_BLANK: &[u8; 4] = b"skIp";
const JPEG_COMMENT: u8 = 0xFE;
const WEBP_EXIF_FLAG: u8 = 0x08;
const WEBP_XMP_FLAG: u8 = 0x04;

static STRIPPING: AtomicBool = AtomicBool::new(false);
static ANNOUNCING: AtomicBool = AtomicBool::new(false);
static CLEANED: AtomicUsize = AtomicUsize::new(0);
static WAITING: AtomicBool = AtomicBool::new(false);

pub fn enable(on: bool) {
   STRIPPING.store(on, Ordering::Relaxed);
}

pub fn announce(on: bool) {
   ANNOUNCING.store(on, Ordering::Relaxed);
}

pub fn cleaned(method: &str, url: &str, body: &[u8]) -> Option<Vec<u8>> {
   if !STRIPPING.load(Ordering::Relaxed) || !method.eq_ignore_ascii_case("PUT") || !is_upload(url) {
      return None;
   }
   let mut copy = body.to_vec();
   let changed = if copy.starts_with(&[0xFF, 0xD8]) {
      blank_jpeg(&mut copy)
   } else if copy.starts_with(&PNG_SIGNATURE) {
      blank_png(&mut copy)
   } else if copy.len() >= 12 && &copy[0..4] == b"RIFF" && &copy[8..12] == b"WEBP" {
      blank_webp(&mut copy)
   } else {
      false
   };
   if !changed {
      return None;
   }
   counted();
   Some(copy)
}

fn is_upload(url: &str) -> bool {
   let rest = url
      .strip_prefix("https://")
      .or_else(|| url.strip_prefix("http://"))
      .unwrap_or(url);
   let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
   host.starts_with(UPLOAD_HOST) && host.ends_with(".storage.googleapis.com")
}

fn counted() {
   CLEANED.fetch_add(1, Ordering::Relaxed);
   if !ANNOUNCING.load(Ordering::Relaxed) || WAITING.swap(true, Ordering::AcqRel) {
      return;
   }
   let spawned = thread::Builder::new()
      .name("velacord-image-metadata".to_owned())
      .spawn(|| {
         thread::sleep(ANNOUNCE_AFTER);
         WAITING.store(false, Ordering::Release);
         let count = CLEANED.swap(0, Ordering::AcqRel);
         if count > 0 {
            let plural = if count > 1 { "s" } else { "" };
            phoenix_runtime::toast(&format!("MetaStrip: cleaned {count} image{plural}"));
         }
      });
   if let Err(err) = spawned {
      WAITING.store(false, Ordering::Release);
      log::warn!("image metadata: {err}");
   }
}

fn blank_jpeg(data: &mut [u8]) -> bool {
   let mut changed = false;
   let mut at = 2;
   while at + 1 < data.len() {
      if data[at] != 0xFF {
         return changed;
      }
      let mut marker = data[at + 1];
      while marker == 0xFF && at + 2 < data.len() {
         at += 1;
         marker = data[at + 1];
      }
      if marker == 0xDA || marker == 0xD9 {
         return changed;
      }
      if at + 4 > data.len() {
         return changed;
      }
      let len = usize::from(data[at + 2]) << 8 | usize::from(data[at + 3]);
      let end = at + 2 + len;
      if len < 2 || end > data.len() {
         return changed;
      }
      if matches!(marker, 0xE1 | 0xED | 0xEE | 0xFE) && data[at + 4..end].iter().any(|&byte| byte != 0) {
         data[at + 1] = JPEG_COMMENT;
         data[at + 4..end].fill(0);
         changed = true;
      }
      at = end;
   }
   changed
}

fn blank_png(data: &mut [u8]) -> bool {
   let mut changed = false;
   let mut at = PNG_SIGNATURE.len();
   while at + 12 <= data.len() {
      let len = u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
      let Ok(len) = usize::try_from(len) else {
         return changed;
      };
      let Some(end) = at.checked_add(12).and_then(|head| head.checked_add(len)) else {
         return changed;
      };
      if end > data.len() {
         return changed;
      }
      let kind = [data[at + 4], data[at + 5], data[at + 6], data[at + 7]];
      if PNG_DROPPED.iter().any(|dropped| **dropped == kind) {
         data[at + 4..at + 8].copy_from_slice(PNG_BLANK);
         data[at + 8..end - 4].fill(0);
         let crc = crc32(&data[at + 4..end - 4]);
         data[end - 4..end].copy_from_slice(&crc.to_be_bytes());
         changed = true;
      }
      if &kind == b"IEND" {
         return changed;
      }
      at = end;
   }
   changed
}

fn blank_webp(data: &mut [u8]) -> bool {
   let mut changed = false;
   let mut flags_at = None;
   let mut at = 12;
   while at + 8 <= data.len() {
      let kind = [data[at], data[at + 1], data[at + 2], data[at + 3]];
      let len = u32::from_le_bytes([data[at + 4], data[at + 5], data[at + 6], data[at + 7]]);
      let Ok(len) = usize::try_from(len) else {
         return changed;
      };
      let Some(end) = (at + 8).checked_add(len) else {
         return changed;
      };
      if end > data.len() {
         return changed;
      }
      match &kind {
         b"VP8X" if len >= 1 => flags_at = Some(at + 8),
         b"EXIF" | b"XMP " => {
            data[at..at + 4].copy_from_slice(b"JUNK");
            data[at + 8..end].fill(0);
            changed = true;
         },
         _ => {},
      }
      at = end + (len & 1);
   }
   if changed && let Some(flags) = flags_at {
      data[flags] &= !(WEBP_EXIF_FLAG | WEBP_XMP_FLAG);
   }
   changed
}

fn crc32(bytes: &[u8]) -> u32 {
   let mut crc = u32::MAX;
   for &byte in bytes {
      crc ^= u32::from(byte);
      for _ in 0..8 {
         let low = crc & 1;
         crc >>= 1;
         if low != 0 {
            crc ^= 0xEDB8_8320;
         }
      }
   }
   !crc
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn blanks_jpeg_exif_and_keeps_size() {
      let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x06, b'E', b'x', b'i', b'f', 0xFF, 0xDA, 1, 2];
      let size = jpeg.len();
      assert!(blank_jpeg(&mut jpeg));
      assert_eq!(jpeg.len(), size);
      assert_eq!(jpeg[3], JPEG_COMMENT);
      assert_eq!(&jpeg[6..10], &[0, 0, 0, 0]);
      assert_eq!(&jpeg[10..], &[0xFF, 0xDA, 1, 2]);
   }

   #[test]
   fn blanks_png_text_with_a_valid_crc() {
      let mut png = PNG_SIGNATURE.to_vec();
      png.extend_from_slice(&[0, 0, 0, 2]);
      png.extend_from_slice(b"tEXtab");
      png.extend_from_slice(&crc32(b"tEXtab").to_be_bytes());
      png.extend_from_slice(&[0, 0, 0, 0]);
      png.extend_from_slice(b"IEND");
      png.extend_from_slice(&crc32(b"IEND").to_be_bytes());
      assert!(blank_png(&mut png));
      assert_eq!(&png[12..16], PNG_BLANK);
      assert_eq!(&png[16..18], &[0, 0]);
      let mut blank = PNG_BLANK.to_vec();
      blank.extend_from_slice(&[0, 0]);
      assert_eq!(&png[18..22], &crc32(&blank).to_be_bytes());
   }

   #[test]
   fn knows_the_upload_host() {
      assert!(is_upload(
         "https://discord-attachments-uploads-prd.storage.googleapis.com/abc/file.jpg?upload_id=1"
      ));
      assert!(!is_upload("https://discord.com/api/v9/channels/1/attachments"));
      assert!(!is_upload("https://evil.example/discord-attachments-uploads.storage.googleapis.com"));
   }
}
