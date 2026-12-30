use std::{
   ptr,
   str,
   sync::LazyLock,
};

use phoenix_sigs::locate::http::HEADERS_SIZE;

use super::{
   bytes::Bytes,
   memory::Blocks,
};

pub type Headers = Vec<(String, String)>;

pub const MOST: usize = 256;
const REMOVED: u64 = 2;
const FREE: u32 = 0xFFFF;

static KNOWN: LazyLock<Vec<&str>> = LazyLock::new(|| {
   let names =
      "accept accept-charset accept-encoding accept-language accept-ranges \
       access-control-allow-credentials access-control-allow-headers access-control-allow-methods \
       access-control-allow-origin access-control-expose-headers access-control-max-age \
       access-control-request-headers access-control-request-method age allow alt-svc \
       authorization cache-control cache-status cdn-cache-control connection content-disposition \
       content-encoding content-language content-length content-location content-range \
       content-security-policy content-security-policy-report-only content-type cookie dnt date \
       etag expect expires forwarded from host if-match if-modified-since if-none-match if-range \
       if-unmodified-since last-modified link location max-forwards origin pragma \
       proxy-authenticate proxy-authorization public-key-pins public-key-pins-report-only range \
       referer referrer-policy refresh retry-after sec-websocket-accept sec-websocket-extensions \
       sec-websocket-key sec-websocket-protocol sec-websocket-version server set-cookie \
       strict-transport-security te trailer transfer-encoding user-agent upgrade \
       upgrade-insecure-requests vary via warning www-authenticate x-content-type-options \
       x-dns-prefetch-control x-frame-options x-xss-protection";
   names.split_whitespace().collect()
});

#[repr(C)]
struct List<T> {
   cap:   usize,
   start: *const T,
   len:   usize,
}

impl<T> List<T> {
   const fn empty(place: *const T) -> Self {
      Self {
         cap:   0,
         start: place,
         len:   0,
      }
   }
}

#[repr(C)]
struct Bucket {
   state:     u64,
   links:     [u64; 2],
   value:     Bytes,
   sensitive: u64,
   name:      Bytes,
   hash:      u64,
}

#[repr(C)]
pub struct HeaderTable {
   danger:  [u64; 3],
   buckets: List<Bucket>,
   extra:   List<usize>,
   slots:   *const u32,
   count:   usize,
   mask:    u64,
}

const _: () = assert!(size_of::<Bucket>() == 0x68 && size_of::<HeaderTable>() == HEADERS_SIZE);

impl Bucket {
   unsafe fn name(&self) -> Option<String> {
      if let Some(number) = self.name.as_number() {
         return KNOWN.get(number & 0xFF).map(|&name| name.to_owned());
      }
      text(unsafe { self.name.read() })
   }
}

fn text(bytes: &[u8]) -> Option<String> {
   str::from_utf8(bytes).ok().map(str::to_owned)
}

impl HeaderTable {
   unsafe fn held(&self) -> impl Iterator<Item = &Bucket> {
      let List { start, len, .. } = self.buckets;
      let buckets = if start.is_null() || len > MOST {
         &[]
      } else {
         unsafe { std::slice::from_raw_parts(start, len) }
      };
      buckets
         .iter()
         .filter(|bucket| bucket.state & 0xFF != REMOVED)
   }

   pub unsafe fn read(&self) -> Headers {
      let named = |bucket: &Bucket| unsafe { Some((bucket.name()?, text(bucket.value.read())?)) };
      unsafe { self.held() }.filter_map(named).collect()
   }

   pub unsafe fn sensitive(&self) -> Vec<String> {
      unsafe { self.held() }
         .filter(|bucket| bucket.sensitive & 0xFF == 1)
         .filter_map(|bucket| unsafe { bucket.name() })
         .collect()
   }

   pub fn build(headers: &[Header], blocks: &mut Blocks) -> Result<Self, String> {
      let hashes = Vec::from_iter(headers.iter().map(|header| header.hash));
      let table = table(&hashes);
      let mut map = Self {
         danger:  [0; 3],
         buckets: List::empty(ptr::without_provenance(align_of::<Bucket>())),
         extra:   List::empty(ptr::without_provenance(align_of::<usize>())),
         slots:   ptr::without_provenance(2),
         count:   table.len(),
         mask:    table.len().saturating_sub(1) as u64,
      };
      if headers.is_empty() {
         return Ok(map);
      }
      let slots = blocks.take(size_of_val(&table[..]), 2)?;
      let buckets = blocks.take(headers.len() * size_of::<Bucket>(), align_of::<Bucket>())?;
      unsafe {
         ptr::copy_nonoverlapping(table.as_ptr().cast(), slots, size_of_val(&table[..]));
         for (at, header) in headers.iter().enumerate() {
            let place = buckets.add(at * size_of::<Bucket>());
            place.cast::<Bucket>().write_unaligned(header.bucket());
         }
      }
      map.slots = slots.cast_const().cast();
      map.buckets = List {
         cap:   headers.len(),
         start: buckets.cast_const().cast(),
         len:   headers.len(),
      };
      Ok(map)
   }
}

enum Name {
   Known(u8),
   Own(String),
}

pub struct Header {
   name:      Name,
   value:     String,
   sensitive: bool,
   hash:      u16,
}

impl Header {
   pub fn new(name: &str, value: &str, sensitive: bool) -> Result<Self, String> {
      if name.is_empty() || !name.bytes().all(allowed) {
         return Err(format!("no header can be called {name:?}"));
      }
      if value
         .bytes()
         .any(|byte| byte.is_ascii_control() && byte != b'\t')
      {
         return Err(format!("the value of {name} has a control character in it"));
      }
      let known = KNOWN.iter().position(|&known| known == name);
      let known = known.and_then(|at| u8::try_from(at).ok());
      let name = known.map_or_else(|| Name::Own(name.to_owned()), Name::Known);
      Ok(Self {
         hash: hash(&name),
         name,
         value: value.to_owned(),
         sensitive,
      })
   }

   fn bucket(&self) -> Bucket {
      Bucket {
         state:     0,
         links:     [0; 2],
         value:     Bytes::new(self.value.clone().into_bytes()),
         sensitive: self.sensitive.into(),
         name:      match &self.name {
            Name::Known(number) => Bytes::number((*number).into()),
            Name::Own(name) => Bytes::new(name.clone().into_bytes()),
         },
         hash:      self.hash.into(),
      }
   }
}

fn allowed(byte: u8) -> bool {
   byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

fn hash(name: &Name) -> u16 {
   let fnv = |hash: u64, bytes: &[u8]| {
      bytes.iter().fold(hash, |hash, &byte| {
         (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
      })
   };
   let start = 0xCBF2_9CE4_8422_2325;
   let hash = match name {
      Name::Known(number) => fnv(fnv(start, &[0; 8]), &u64::from(*number).to_le_bytes()),
      Name::Own(name) => fnv(fnv(start, &1_u64.to_le_bytes()), name.as_bytes()),
   };
   (hash & 0x7FFF) as u16
}

fn table(hashes: &[u16]) -> Vec<u32> {
   if hashes.is_empty() {
      return Vec::new();
   }
   let size = (hashes.len() + hashes.len() / 3).next_power_of_two();
   let mut slots = vec![FREE; size];
   for (index, &hash) in (0_u32..).zip(hashes) {
      let mut placed = u32::from(hash) << 16 | index;
      let mut moved = 0;
      let mut at = home(placed, size);
      while slots[at] & 0xFFFF != FREE {
         let other = moved_by(slots[at], at, size);
         if other < moved {
            std::mem::swap(&mut slots[at], &mut placed);
            moved = other;
         }
         moved += 1;
         at = (at + 1) % size;
      }
      slots[at] = placed;
   }
   slots
}

const fn home(slot: u32, size: usize) -> usize {
   (slot >> 16) as usize % size
}

const fn moved_by(slot: u32, at: usize, size: usize) -> usize {
   (at + size - home(slot, size)) % size
}

#[cfg(test)]
mod tests {
   use super::*;

   fn find(slots: &[u32], hash: u16) -> Option<u32> {
      let size = slots.len();
      let mut at = usize::from(hash) % size;
      for moved in 0..size {
         let slot = slots[at];
         if slot & 0xFFFF == FREE || moved > moved_by(slot, at, size) {
            return None;
         }
         if slot >> 16 == u32::from(hash) {
            return Some(slot & 0xFFFF);
         }
         at = (at + 1) % size;
      }
      None
   }

   #[test]
   fn known_names_have_their_fixed_numbers() {
      assert_eq!(KNOWN.len(), 81);
      for (number, name) in [
         (0, "accept"),
         (14, "allow"),
         (16, "authorization"),
         (29, "content-type"),
         (30, "cookie"),
         (46, "location"),
         (70, "user-agent"),
         (80, "x-xss-protection"),
      ] {
         assert_eq!(KNOWN[number], name);
      }
   }

   #[test]
   fn hashes_are_the_ones_discord_makes() {
      for (name, hash) in [
         ("cookie", 0x433B),
         ("user-agent", 0x47E3),
         ("authorization", 0x675),
         ("x-discord-timezone", 0xA5F),
         ("x-super-properties", 0x1A88),
         ("x-installation-id", 0x353F),
      ] {
         assert_eq!(Header::new(name, "v", false).unwrap().hash, hash, "{name}");
      }
   }

   #[test]
   fn every_header_is_found_where_http_looks() {
      let hashes = [5, 5, 6, 5, 7, 0x7FFF, 0x3F, 0x1F, 4, 4, 13, 21, 29];
      let slots = table(&hashes);
      assert_eq!(slots.len(), 32);
      for (index, &hash) in (0_u32..).zip(&hashes) {
         assert!(slots.iter().any(|slot| slot & 0xFFFF == index), "{index}");
         assert!(find(&slots, hash).is_some(), "{hash}");
      }
      assert_eq!(find(&slots, 0x100), None);
      assert!(table(&[]).is_empty());
   }

   #[test]
   fn unfit_headers_are_refused() {
      for (name, value) in [
         ("", "v"),
         ("bad name", "v"),
         ("Upper", "v"),
         ("x-ok", "line\r\nbreak"),
         ("x-ok", "\u{7F}"),
      ] {
         assert!(
            Header::new(name, value, false).is_err(),
            "{name:?} {value:?}"
         );
      }
      assert!(Header::new("x-ok", "a\tb ä", false).is_ok());
   }

   #[test]
   fn a_map_reads_back_as_it_was_written() {
      let headers = [
         ("cookie", "a=b", true),
         ("x-own", "value", false),
         ("accept", "*/*", false),
      ];
      let buckets = headers
         .map(|(name, value, sensitive)| Header::new(name, value, sensitive).unwrap().bucket());
      let mut map = HeaderTable::build(&[], &mut Blocks::default()).unwrap();
      assert_eq!(unsafe { map.read() }, []);
      map.buckets = List {
         cap:   buckets.len(),
         start: buckets.as_ptr(),
         len:   buckets.len(),
      };
      let expected = headers.map(|(name, value, _)| (name.to_owned(), value.to_owned()));
      assert_eq!(unsafe { map.read() }, expected);
      assert_eq!(unsafe { map.sensitive() }, ["cookie"]);
      let mut buckets = buckets;
      buckets[1].state = REMOVED;
      map.buckets.start = buckets.as_ptr();
      assert_eq!(unsafe { map.read() }.len(), 2);
      map.buckets.len = MOST + 1;
      assert_eq!(unsafe { map.read() }, []);
      for bucket in buckets {
         unsafe {
            bucket.name.release();
            bucket.value.release();
         }
      }
   }
}
