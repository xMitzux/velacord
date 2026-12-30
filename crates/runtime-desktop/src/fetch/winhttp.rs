use std::{
   ffi::c_void,
   io,
   iter,
   ptr,
   slice,
};

use phoenix_runtime::fetch::{
   LIMIT,
   Request,
   Response,
   WAIT_LIMIT_MS,
};
use windows_sys::Win32::{
   Networking::WinHttp::{
      URL_COMPONENTS,
      WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
      WINHTTP_ADDREQ_FLAG_ADD,
      WINHTTP_ADDREQ_FLAG_REPLACE,
      WINHTTP_FLAG_SECURE,
      WINHTTP_INTERNET_SCHEME_HTTP,
      WINHTTP_INTERNET_SCHEME_HTTPS,
      WINHTTP_OPTION_IPV6_FAST_FALLBACK,
      WINHTTP_OPTION_REDIRECT_POLICY,
      WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
      WINHTTP_QUERY_FLAG_NUMBER,
      WINHTTP_QUERY_RAW_HEADERS_CRLF,
      WINHTTP_QUERY_STATUS_CODE,
      WinHttpAddRequestHeaders,
      WinHttpCloseHandle,
      WinHttpConnect,
      WinHttpCrackUrl,
      WinHttpOpen,
      WinHttpOpenRequest,
      WinHttpQueryHeaders,
      WinHttpReadData,
      WinHttpReceiveResponse,
      WinHttpSendRequest,
      WinHttpSetOption,
      WinHttpSetTimeouts,
   },
   System::{
      Diagnostics::Debug::{
         FORMAT_MESSAGE_FROM_HMODULE,
         FORMAT_MESSAGE_IGNORE_INSERTS,
         FormatMessageW,
      },
      LibraryLoader::GetModuleHandleW,
   },
};

use super::Trouble;

const AT_ONCE: u32 = 64 << 10;
const NUMBER_SIZE: u32 = u32::BITS / 8;
const UNTIL_THE_END: u32 = u32::MAX;
const ROOT: &[u16] = &[0x2F];

fn wide(text: &str) -> Vec<u16> {
   text.encode_utf16().chain(iter::once(0)).collect()
}

struct Target {
   secure: bool,
   host:   Vec<u16>,
   port:   u16,
   object: Vec<u16>,
}

impl Target {
   fn of(url: &str) -> Result<Self, Trouble> {
      let url = wide(url);
      let mut parts = URL_COMPONENTS {
         dwStructSize: size_of::<URL_COMPONENTS>() as u32,
         dwHostNameLength: UNTIL_THE_END,
         dwUrlPathLength: UNTIL_THE_END,
         dwExtraInfoLength: UNTIL_THE_END,
         ..URL_COMPONENTS::default()
      };
      if unsafe { WinHttpCrackUrl(url.as_ptr(), 0, 0, &raw mut parts) } == 0 {
         return Err(Trouble::NotHttp);
      }
      let secure = match parts.nScheme {
         WINHTTP_INTERNET_SCHEME_HTTPS => true,
         WINHTTP_INTERNET_SCHEME_HTTP => false,
         _ => return Err(Trouble::NotHttp),
      };
      let host = unsafe { words(parts.lpszHostName, parts.dwHostNameLength) };
      let mut path = unsafe { words(parts.lpszUrlPath, parts.dwUrlPathLength) };
      let query = unsafe { words(parts.lpszExtraInfo, parts.dwExtraInfoLength) };
      if path.is_empty() {
         path = ROOT;
      }
      Ok(Self {
         secure,
         host: [host, &[0]].concat(),
         port: parts.nPort,
         object: [path, query, &[0]].concat(),
      })
   }
}

const unsafe fn words<'a>(start: *const u16, len: u32) -> &'a [u16] {
   if start.is_null() {
      return &[];
   }
   unsafe { slice::from_raw_parts(start, len as usize) }
}

struct Handle(*mut c_void);

impl Drop for Handle {
   fn drop(&mut self) {
      unsafe { WinHttpCloseHandle(self.0) };
   }
}

impl Handle {
   fn new(step: &str, handle: *mut c_void) -> Result<Self, Trouble> {
      if handle.is_null() {
         return Err(broken(step));
      }
      Ok(Self(handle))
   }

   fn option(&self, option: u32, value: u32) -> i32 {
      unsafe { WinHttpSetOption(self.0, option, (&raw const value).cast(), NUMBER_SIZE) }
   }

   fn query(&self, what: u32, into: *mut c_void, size: &mut u32) -> i32 {
      unsafe { WinHttpQueryHeaders(self.0, what, ptr::null(), into, size, ptr::null_mut()) }
   }

   fn status(&self) -> Result<u32, Trouble> {
      let mut status = 0_u32;
      let mut size = NUMBER_SIZE;
      let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
      let place = (&raw mut status).cast();
      done("WinHttpQueryHeaders", self.query(what, place, &mut size))?;
      Ok(status)
   }

   fn headers(&self) -> Result<Vec<(String, String)>, Trouble> {
      let mut size = 0;
      self.query(WINHTTP_QUERY_RAW_HEADERS_CRLF, ptr::null_mut(), &mut size);
      let mut text = vec![0_u16; size.div_ceil(2) as usize];
      if size > 0 {
         let place = text.as_mut_ptr().cast();
         let read = self.query(WINHTTP_QUERY_RAW_HEADERS_CRLF, place, &mut size);
         done("WinHttpQueryHeaders", read)?;
      }
      text.truncate(size as usize / 2);
      let text = String::from_utf16_lossy(&text);
      let headers = text.split("\r\n").skip(1).filter_map(|line| {
         let (name, value) = line.split_once(':')?;
         Some((name.trim().to_owned(), value.trim().to_owned()))
      });
      Ok(headers.collect())
   }

   fn body(&self) -> Result<Vec<u8>, Trouble> {
      let mut body = Vec::new();
      let mut part = vec![0_u8; AT_ONCE as usize];
      loop {
         let mut read = 0;
         done("WinHttpReadData", unsafe {
            WinHttpReadData(self.0, part.as_mut_ptr().cast(), AT_ONCE, &raw mut read)
         })?;
         let part = &part[..read as usize];
         if part.is_empty() {
            return Ok(body);
         }
         if body.len() + part.len() > LIMIT {
            return Err(Trouble::TooLarge);
         }
         body.extend_from_slice(part);
      }
   }
}

pub fn exchange(request: &Request) -> Result<Response, Trouble> {
   let target = Target::of(&request.url)?;
   let session = Handle::new("WinHttpOpen", unsafe {
      let (agent, proxy) = (wide("Velacord"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY);
      WinHttpOpen(agent.as_ptr(), proxy, ptr::null(), ptr::null(), 0)
   })?;
   done("WinHttpSetTimeouts", unsafe {
      WinHttpSetTimeouts(
         session.0,
         WAIT_LIMIT_MS,
         WAIT_LIMIT_MS,
         WAIT_LIMIT_MS,
         WAIT_LIMIT_MS,
      )
   })?;
   if session.option(WINHTTP_OPTION_IPV6_FAST_FALLBACK, 1) == 0 {
      log::debug!("fetch: this Windows tries IPv6 and IPv4 one after the other");
   }
   let host = Handle::new("WinHttpConnect", unsafe {
      WinHttpConnect(session.0, target.host.as_ptr(), target.port, 0)
   })?;
   let asked = Handle::new("WinHttpOpenRequest", unsafe {
      WinHttpOpenRequest(
         host.0,
         wide(&request.method).as_ptr(),
         target.object.as_ptr(),
         ptr::null(),
         ptr::null(),
         ptr::null(),
         if target.secure {
            WINHTTP_FLAG_SECURE
         } else {
            0
         },
      )
   })?;
   if !request.redirects {
      let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
      let set = asked.option(WINHTTP_OPTION_REDIRECT_POLICY, never);
      done("WinHttpSetOption", set)?;
   }
   for (name, value) in &request.headers {
      let line = wide(&format!("{name}: {value}"));
      let how = WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE;
      done("WinHttpAddRequestHeaders", unsafe {
         WinHttpAddRequestHeaders(asked.0, line.as_ptr(), UNTIL_THE_END, how)
      })?;
   }
   let body = request.body.as_deref().unwrap_or_default();
   let size = u32::try_from(body.len()).map_err(|_| Trouble::TooLarge)?;
   done("WinHttpSendRequest", unsafe {
      WinHttpSendRequest(asked.0, ptr::null(), 0, body.as_ptr().cast(), size, size, 0)
   })?;
   done("WinHttpReceiveResponse", unsafe {
      WinHttpReceiveResponse(asked.0, ptr::null_mut())
   })?;
   Ok(Response {
      status:  asked.status()?.cast_signed(),
      headers: asked.headers()?,
      body:    asked.body()?,
   })
}

fn done(step: &str, worked: i32) -> Result<(), Trouble> {
   if worked == 0 {
      Err(broken(step))
   } else {
      Ok(())
   }
}

fn broken(step: &str) -> Trouble {
   let err = io::Error::last_os_error();
   let said = err.raw_os_error().and_then(said_by_winhttp);
   let why = said.unwrap_or_else(|| err.to_string());
   Trouble::Other(format!("{step}: {why}"))
}

fn said_by_winhttp(code: i32) -> Option<String> {
   if !(12_000..13_000).contains(&code) {
      return None;
   }
   let mut text = [0_u16; 512];
   let len = unsafe {
      FormatMessageW(
         FORMAT_MESSAGE_FROM_HMODULE | FORMAT_MESSAGE_IGNORE_INSERTS,
         GetModuleHandleW(wide("winhttp.dll").as_ptr()),
         code.cast_unsigned(),
         0,
         text.as_mut_ptr(),
         text.len() as u32,
         ptr::null(),
      )
   };
   let text = String::from_utf16_lossy(&text[..len as usize]);
   let text = text.trim_end();
   (!text.is_empty()).then(|| format!("{text} (os error {code})"))
}
