use std::{
   ffi::{
      CStr,
      CString,
      c_char,
      c_int,
      c_long,
      c_void,
   },
   mem,
   ptr,
   slice,
   sync::LazyLock,
};

use phoenix_runtime::fetch::{
   LIMIT,
   Request,
   Response,
   TIMEOUT_MS,
};

use super::Trouble;

const LIBRARY: &CStr = if cfg!(target_os = "macos") {
   c"/usr/lib/libcurl.4.dylib"
} else {
   c"libcurl.so.4"
};

type Easy = *mut c_void;
type Lines = *mut c_void;
type Taker = extern "C" fn(*const u8, usize, usize, *mut Answer) -> usize;

mod option {
   use std::ffi::c_int;

   pub const LOW_SPEED_LIMIT: c_int = 19;
   pub const LOW_SPEED_TIME: c_int = 20;
   pub const NOBODY: c_int = 44;
   pub const FOLLOWLOCATION: c_int = 52;
   pub const MAXREDIRS: c_int = 68;
   pub const NOSIGNAL: c_int = 99;
   pub const CONNECTTIMEOUT_MS: c_int = 156;
   pub const PROTOCOLS: c_int = 181;
   pub const REDIR_PROTOCOLS: c_int = 182;
   pub const WRITEDATA: c_int = 10_001;
   pub const URL: c_int = 10_002;
   pub const POSTFIELDS: c_int = 10_015;
   pub const USERAGENT: c_int = 10_018;
   pub const HTTPHEADER: c_int = 10_023;
   pub const HEADERDATA: c_int = 10_029;
   pub const CUSTOMREQUEST: c_int = 10_036;
   pub const WRITEFUNCTION: c_int = 20_011;
   pub const HEADERFUNCTION: c_int = 20_079;
   pub const POSTFIELDSIZE_LARGE: c_int = 30_120;
}

const EVERYTHING: c_long = 3;
const HTTP: c_long = 1;
const HTTPS: c_long = 2;
const RESPONSE_CODE: c_int = 0x20_0002;
const MOST_REDIRECTS: c_long = 10;
const UNSUPPORTED_PROTOCOL: c_int = 1;
const MALFORMED_URL: c_int = 3;

struct Curl {
   open:    unsafe extern "C" fn() -> Easy,
   set:     unsafe extern "C" fn(Easy, c_int, ...) -> c_int,
   perform: unsafe extern "C" fn(Easy) -> c_int,
   ask:     unsafe extern "C" fn(Easy, c_int, ...) -> c_int,
   close:   unsafe extern "C" fn(Easy),
   explain: unsafe extern "C" fn(c_int) -> *const c_char,
   append:  unsafe extern "C" fn(Lines, *const c_char) -> Lines,
   forget:  unsafe extern "C" fn(Lines),
}

static CURL: LazyLock<Option<Curl>> = LazyLock::new(|| unsafe { Curl::load() });

pub unsafe fn sym<T>(library: *mut c_void, name: &CStr) -> Option<T> {
   const { assert!(size_of::<T>() == size_of::<*mut c_void>()) };
   let place = unsafe { libc::dlsym(library, name.as_ptr()) };
   (!place.is_null()).then(|| unsafe { mem::transmute_copy(&place) })
}

impl Curl {
   unsafe fn load() -> Option<Self> {
      unsafe {
         let library = libc::dlopen(LIBRARY.as_ptr(), libc::RTLD_NOW);
         if library.is_null() {
            let name = LIBRARY.to_string_lossy();
            log::warn!("fetch: {name} is not installed, HTTP is off");
            return None;
         }
         let prepare: unsafe extern "C" fn(c_long) -> c_int = sym(library, c"curl_global_init")?;
         let curl = Self {
            open:    sym(library, c"curl_easy_init")?,
            set:     sym(library, c"curl_easy_setopt")?,
            perform: sym(library, c"curl_easy_perform")?,
            ask:     sym(library, c"curl_easy_getinfo")?,
            close:   sym(library, c"curl_easy_cleanup")?,
            explain: sym(library, c"curl_easy_strerror")?,
            append:  sym(library, c"curl_slist_append")?,
            forget:  sym(library, c"curl_slist_free_all")?,
         };
         (prepare(EVERYTHING) == 0).then_some(curl)
      }
   }

   fn worked(&self, code: c_int) -> Result<(), Trouble> {
      if code == 0 {
         return Ok(());
      }
      let why = unsafe { CStr::from_ptr((self.explain)(code)) };
      Err(Trouble::Other(format!("curl: {}", why.to_string_lossy())))
   }
}

struct Call<'a> {
   curl:  &'a Curl,
   easy:  Easy,
   lines: Lines,
}

impl Drop for Call<'_> {
   fn drop(&mut self) {
      unsafe {
         (self.curl.close)(self.easy);
         (self.curl.forget)(self.lines);
      }
   }
}

impl<'a> Call<'a> {
   fn open(curl: &'a Curl) -> Result<Self, Trouble> {
      let easy = unsafe { (curl.open)() };
      if easy.is_null() {
         return Err(Trouble::Other("curl_easy_init failed".to_owned()));
      }
      Ok(Self {
         curl,
         easy,
         lines: ptr::null_mut(),
      })
   }

   fn number(&self, option: c_int, value: c_long) -> Result<(), Trouble> {
      self
         .curl
         .worked(unsafe { (self.curl.set)(self.easy, option, value) })
   }

   fn place<T>(&self, option: c_int, value: *const T) -> Result<(), Trouble> {
      self
         .curl
         .worked(unsafe { (self.curl.set)(self.easy, option, value.cast::<c_void>()) })
   }

   fn taker(&self, option: c_int, taker: Taker) -> Result<(), Trouble> {
      self.place(option, taker as *const c_void)
   }

   fn line(&mut self, line: &str) -> Result<(), Trouble> {
      let line = CString::new(line).map_err(|_| Trouble::Other("bad header".to_owned()))?;
      let lines = unsafe { (self.curl.append)(self.lines, line.as_ptr()) };
      if lines.is_null() {
         return Err(Trouble::Other("curl_slist_append failed".to_owned()));
      }
      self.lines = lines;
      Ok(())
   }

   fn headers(&mut self, headers: &[(String, String)]) -> Result<(), Trouble> {
      let mut has_type = false;
      for (name, value) in headers {
         has_type |= name.eq_ignore_ascii_case("content-type");
         self.line(&if value.is_empty() {
            format!("{name};")
         } else {
            format!("{name}: {value}")
         })?;
      }
      if !has_type {
         self.line("Content-Type:")?;
      }
      self.line("Expect:")?;
      self.place(option::HTTPHEADER, self.lines)
   }

   fn status(&self) -> Result<i32, Trouble> {
      let mut status: c_long = 0;
      self
         .curl
         .worked(unsafe { (self.curl.ask)(self.easy, RESPONSE_CODE, &raw mut status) })?;
      Ok(i32::try_from(status).unwrap_or(0))
   }
}

#[derive(Default)]
struct Answer {
   headers:   Vec<(String, String)>,
   body:      Vec<u8>,
   too_large: bool,
}

impl Answer {
   fn header(&mut self, line: &str) {
      let line = line.trim_end_matches(['\r', '\n']);
      if line.starts_with("HTTP/") {
         self.headers.clear();
      } else if line.starts_with([' ', '\t']) {
         if let Some((_, value)) = self.headers.last_mut() {
            value.push(' ');
            value.push_str(line.trim());
         }
      } else if let Some((name, value)) = line.split_once(':') {
         let header = (name.trim().to_owned(), value.trim().to_owned());
         self.headers.push(header);
      }
   }
}

const unsafe fn part<'a>(start: *const u8, len: usize) -> &'a [u8] {
   if len == 0 {
      return &[];
   }
   unsafe { slice::from_raw_parts(start, len) }
}

extern "C" fn take_header(start: *const u8, size: usize, count: usize, to: *mut Answer) -> usize {
   let line = unsafe { part(start, size * count) };
   unsafe { &mut *to }.header(&String::from_utf8_lossy(line));
   line.len()
}

extern "C" fn take_body(start: *const u8, size: usize, count: usize, to: *mut Answer) -> usize {
   let (part, answer) = unsafe { (part(start, size * count), &mut *to) };
   if answer.body.len() + part.len() > LIMIT {
      answer.too_large = true;
      return 0;
   }
   answer.body.extend_from_slice(part);
   part.len()
}

pub(super) fn exchange(request: &Request) -> Result<Response, Trouble> {
   let curl = CURL
      .as_ref()
      .ok_or_else(|| Trouble::Other(format!("{} is not available", LIBRARY.to_string_lossy())))?;
   let url = CString::new(request.url.as_str()).map_err(|_| Trouble::NotHttp)?;
   let method = CString::new(request.method.as_str())
      .map_err(|_| Trouble::Other("the method has a NUL byte".to_owned()))?;
   let body = request.body.as_deref().unwrap_or_default();
   let size = c_long::try_from(body.len()).map_err(|_| Trouble::TooLarge)?;

   let mut answer = Answer::default();
   let to = &raw mut answer;
   let mut call = Call::open(curl)?;
   call.headers(&request.headers)?;
   call.place(option::URL, url.as_ptr())?;
   call.place(option::USERAGENT, c"Velacord".as_ptr())?;
   for (option, value) in [
      (option::PROTOCOLS, HTTP | HTTPS),
      (option::REDIR_PROTOCOLS, HTTPS),
      (option::FOLLOWLOCATION, request.follow_redirects.into()),
      (option::MAXREDIRS, MOST_REDIRECTS),
      (option::NOSIGNAL, 1),
      (option::CONNECTTIMEOUT_MS, TIMEOUT_MS.into()),
      (option::LOW_SPEED_LIMIT, 1),
      (option::LOW_SPEED_TIME, (TIMEOUT_MS / 1000).into()),
   ] {
      call.number(option, value)?;
   }
   call.taker(option::HEADERFUNCTION, take_header)?;
   call.place(option::HEADERDATA, to)?;
   call.taker(option::WRITEFUNCTION, take_body)?;
   call.place(option::WRITEDATA, to)?;
   match request.method.to_ascii_uppercase().as_str() {
      "GET" => {},
      "HEAD" => call.number(option::NOBODY, 1)?,
      name => {
         call.number(option::POSTFIELDSIZE_LARGE, size)?;
         call.place(option::POSTFIELDS, body.as_ptr())?;
         if name != "POST" {
            call.place(option::CUSTOMREQUEST, method.as_ptr())?;
         }
      },
   }

   let code = unsafe { (curl.perform)(call.easy) };
   let status = call.status();
   drop(call);
   if answer.too_large {
      return Err(Trouble::TooLarge);
   }
   if matches!(code, UNSUPPORTED_PROTOCOL | MALFORMED_URL) {
      return Err(Trouble::NotHttp);
   }
   curl.worked(code)?;
   let Answer { headers, body, .. } = answer;
   Ok(Response {
      status: status?,
      headers,
      body,
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_the_last_answers_headers_stay() {
      let mut answer = Answer::default();
      for line in [
         "HTTP/1.1 302 Found\r\n",
         "Location: /a\r\n",
         "\r\n",
         "HTTP/2 200\r\n",
         "X-One: a:b \r\n",
         "\tmore\r\n",
         "odd\r\n",
      ] {
         answer.header(line);
      }
      assert_eq!(answer.headers, [(
         "X-One".to_owned(),
         "a:b more".to_owned()
      )]);
   }
}
