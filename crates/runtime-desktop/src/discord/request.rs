use std::{
   borrow::Cow,
   ffi::c_void,
   str,
};

use phoenix_sigs::locate::http::{
   BODY_BYTES,
   STRING_BYTES,
   ShapeOfRequest,
};

use super::{
   bytes::Bytes,
   headers::{
      HeaderTable,
      Headers,
   },
   memory::{
      self,
      VecParts,
   },
};

pub const METHODS: [&str; 10] = [
   "OPTIONS", "GET", "POST", "PUT", "DELETE", "HEAD", "TRACE", "CONNECT", "PATCH", "QUERY",
];

#[repr(C)]
pub struct Body {
   pub tag:   u64,
   pub bytes: Bytes,
   _rest:     [u64; 2],
}

#[repr(C)]
pub struct Method([u8; STRING_BYTES]);

const _: () = assert!(size_of::<Body>() == BODY_BYTES && size_of::<VecParts>() == STRING_BYTES);

impl Body {
   pub const fn new(tag: u64, bytes: Bytes) -> Self {
      Self {
         tag,
         bytes,
         _rest: [0; 2],
      }
   }
}

impl Method {
   pub const fn known(number: u8) -> Self {
      let mut bytes = [0; STRING_BYTES];
      bytes[0] = number;
      Self(bytes)
   }

   unsafe fn name(&self) -> Cow<'static, str> {
      const SHORT: u8 = 10;
      const LONG: u8 = 11;
      const LONGEST: usize = 64;
      let word = |at: usize| {
         let word = self.0[at..].first_chunk();
         word.map_or(0, |&word| usize::from_le_bytes(word))
      };
      let name = match self.0[0] {
         SHORT => &self.0[1..=usize::from(self.0[16]).min(15)],
         LONG if word(8) != 0 && word(16) <= LONGEST => unsafe {
            memory::read(std::ptr::with_exposed_provenance(word(8)), word(16))
         },
         number => return Cow::Borrowed(METHODS.get(usize::from(number)).unwrap_or(&"GET")),
      };
      Cow::Owned(String::from_utf8_lossy(name).into_owned())
   }
}

pub struct Sent<'a> {
   pub method:  Cow<'static, str>,
   pub url:     String,
   pub headers: Headers,
   pub body:    &'a [u8],
}

pub struct Request<'a> {
   layout:      ShapeOfRequest,
   pub headers: &'a HeaderTable,
   body:        &'a mut Body,
   url:         &'a mut VecParts,
   method:      &'a Method,
}

impl Request<'_> {
   pub unsafe fn at(place: *mut c_void, layout: ShapeOfRequest) -> Self {
      let part = |at: usize| unsafe { place.byte_add(at) };
      let (body, url, method) = (part(layout.body.at), part(layout.url), part(layout.method));
      unsafe {
         Self {
            layout,
            headers: &*place.cast(),
            body: &mut *body.cast(),
            url: &mut *url.cast(),
            method: &*method.cast(),
         }
      }
   }

   pub unsafe fn read<'a>(&self) -> Sent<'a> {
      unsafe {
         Sent {
            method:  self.method.name(),
            url:     str::from_utf8(self.url.read())
               .unwrap_or_default()
               .to_owned(),
            headers: self.headers.read(),
            body:    if self.has_body() {
               self.body.bytes.read()
            } else {
               &[]
            },
         }
      }
   }

   const fn has_body(&self) -> bool {
      self.body.tag == self.layout.body.filled()
   }

   pub fn set_body(&mut self, content: Vec<u8>) {
      if self.has_body() {
         if self.body.bytes.as_number().is_some() {
            return;
         }
         unsafe { self.body.bytes.release() };
      } else if self.body.tag != self.layout.body.empty {
         return;
      }
      self.body.tag = self.layout.body.filled();
      self.body.bytes = Bytes::new(content);
   }

   pub fn send_to(&mut self, url: &str) -> bool {
      if self.url.ptr.is_null() || !unsafe { self.url.set(url.as_bytes()) } {
         return false;
      }
      if self.has_body() && self.body.bytes.as_number().is_none() {
         unsafe { self.body.bytes.release() };
         self.body.tag = self.layout.body.empty;
      }
      true
   }

   pub const fn send_nowhere(&mut self) {
      self.url.len = 0;
   }
}

#[cfg(test)]
pub mod tests {
   use phoenix_sigs::locate::http::BodyLayout;

   use super::*;

   pub const LAYOUT: ShapeOfRequest = ShapeOfRequest {
      bytes:  0x168,
      body:   BodyLayout {
         at:    0x78,
         empty: 3,
      },
      url:    0xB0,
      method: 0xF8,
   };

   pub struct Made {
      words: Vec<usize>,
      _url:  Vec<u8>,
   }

   impl Made {
      pub fn new(method: u8, url: &str, body: &str) -> Self {
         let mut url = url.as_bytes().to_vec();
         let mut words = vec![0_usize; LAYOUT.bytes / size_of::<usize>()];
         let place = words.as_mut_ptr().cast::<c_void>();
         unsafe {
            place
               .byte_add(LAYOUT.body.at)
               .cast::<Body>()
               .write(Body::new(
                  LAYOUT.body.filled(),
                  Bytes::new(body.as_bytes().to_vec()),
               ));
            place
               .byte_add(LAYOUT.url)
               .cast::<VecParts>()
               .write(VecParts {
                  cap: url.capacity(),
                  ptr: url.as_mut_ptr(),
                  len: url.len(),
               });
            place
               .byte_add(LAYOUT.method)
               .cast::<Method>()
               .write(Method::known(method));
         }
         Self { words, _url: url }
      }

      pub fn request(&mut self) -> Request<'_> {
         unsafe { Request::at(self.words.as_mut_ptr().cast(), LAYOUT) }
      }
   }

   #[test]
   fn a_request_reads_as_discord_wrote_it() {
      let mut made = Made::new(8, "https://discord.com/api/v9/users/@me", r#"{"a":1}"#);
      let mut request = made.request();
      let sent = unsafe { request.read() };
      assert_eq!(sent.method, "PATCH");
      assert_eq!(sent.url, "https://discord.com/api/v9/users/@me");
      assert_eq!(sent.body, br#"{"a":1}"#);
      request.set_body(b"other".to_vec());
      assert_eq!(unsafe { request.read() }.body, b"other");
      assert!(request.send_to("http://127.0.0.1:1/0"));
      let sent = unsafe { request.read() };
      assert_eq!(
         (sent.url.as_str(), sent.body),
         ("http://127.0.0.1:1/0", &b""[..])
      );
      assert!(!request.has_body());
      request.set_body(b"new".to_vec());
      assert_eq!(unsafe { request.read() }.body, b"new");
      request.send_nowhere();
      assert_eq!(unsafe { request.read() }.url, "");
      unsafe { request.body.bytes.release() };
   }

   #[test]
   fn every_kind_of_method_has_a_name() {
      let name = |method: &Method| unsafe { method.name() }.into_owned();
      assert_eq!(name(&Method::known(1)), "GET");
      assert_eq!(name(&Method::known(9)), "QUERY");
      assert_eq!(name(&Method::known(200)), "GET");
      let mut short = Method::known(10);
      short.0[1..5].copy_from_slice(b"LIST");
      short.0[16] = 4;
      assert_eq!(name(&short), "LIST");
      let text = "PROPFIND-WITH-A-LONG-NAME";
      let mut long = Method::known(11);
      long.0[8..16].copy_from_slice(&text.as_ptr().expose_provenance().to_le_bytes());
      long.0[16..].copy_from_slice(&text.len().to_le_bytes());
      assert_eq!(name(&long), text);
      long.0[16..].copy_from_slice(&65_usize.to_le_bytes());
      assert_eq!(name(&long), "GET");
   }
}
