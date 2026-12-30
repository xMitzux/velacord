use std::{
   ffi::c_void,
   fs::File,
   io::{
      self,
      BufWriter,
      Write as _,
   },
   path::Path,
   ptr,
   sync::mpsc::{
      self,
      RecvTimeoutError,
      SyncSender,
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use windows_sys::Win32::{
   Networking::WinHttp::{
      WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
      WINHTTP_FLAG_SECURE,
      WINHTTP_OPTION_IPV6_FAST_FALLBACK,
      WINHTTP_QUERY_CONTENT_LENGTH,
      WINHTTP_QUERY_FLAG_NUMBER,
      WINHTTP_QUERY_STATUS_CODE,
      WinHttpCloseHandle,
      WinHttpConnect,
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

use crate::{
   process::wide,
   trouble::{
      Explain as _,
      Result,
      Trouble,
   },
};

const AT_ONCE: usize = 64 << 10;
const WAITING: usize = 4;
const TEXT_AT_MOST: usize = 4 << 20;
const FILE_AT_MOST: usize = 64 << 20;

type Part = Result<Arrived>;

enum Arrived {
   Size(Option<u64>),
   Bytes(Vec<u8>),
   End,
}

pub fn text(url: &str, limit: Duration) -> Result<String> {
   let mut whole = Vec::new();
   get(url, limit, TEXT_AT_MOST, |part, _| {
      whole.extend_from_slice(part);
      Ok(())
   })?;
   String::from_utf8(whole).map_err(|_| format!("{url} sent something that isn't text").into())
}

pub fn download(
   url: &str,
   to: &Path,
   limit: Duration,
   seen: &mut dyn FnMut(u64, Option<u64>) -> Result<()>,
) -> Result<()> {
   let mut got = 0;
   let writing = || format!("writing {}", to.display());
   let mut file = BufWriter::new(File::create(to).explain(writing)?);
   get(url, limit, FILE_AT_MOST, |part, whole| {
      got += part.len() as u64;
      seen(got, whole)?;
      file.write_all(part).explain(writing)
   })?;
   file.flush().explain(writing)
}

fn get(
   url: &str,
   limit: Duration,
   at_most: usize,
   mut take: impl FnMut(&[u8], Option<u64>) -> Result<()>,
) -> Result<()> {
   let until = Instant::now() + limit;
   let address = Address::read(url)?;
   let (parts, arriving) = mpsc::sync_channel::<Part>(WAITING);
   thread::Builder::new()
      .name("velacord-http".to_owned())
      .spawn(move || {
         let last = address.fetch(limit, &parts).map(|()| Arrived::End);
         let _ = parts.send(last);
      })?;

   let mut size = 0;
   let mut whole = None;
   loop {
      let left = until.saturating_duration_since(Instant::now());
      let part = match arriving.recv_timeout(left) {
         Ok(part) if !left.is_zero() => part.explain(|| url.to_owned())?,
         Err(RecvTimeoutError::Disconnected) => return Err(format!("{url}: it broke off").into()),
         _ => return Err(format!("{url} needed longer than {} s", limit.as_secs_f32()).into()),
      };
      let part = match part {
         Arrived::Size(size) => {
            whole = size;
            continue;
         },
         Arrived::Bytes(part) => part,
         Arrived::End => return Ok(()),
      };
      size += part.len();
      if size > at_most {
         return Err(format!("{url} holds more than {at_most} bytes").into());
      }
      take(&part, whole)?;
   }
}

struct Address {
   secure: bool,
   host:   String,
   port:   u16,
   path:   String,
}

impl Address {
   fn read(url: &str) -> Result<Self> {
      let wrong = |what: &str| Trouble::from(format!("{url} {what}"));
      let (scheme, rest) = url
         .split_once("://")
         .ok_or_else(|| wrong("can't be read as an address"))?;
      let secure = match scheme {
         "https" => true,
         "http" => false,
         _ => return Err(wrong("doesn't start with http:// or https://")),
      };
      let (place, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
      if place.contains(['?', '#', '@']) {
         return Err(wrong("has no plain name of a server"));
      }
      let (host, after) = match place.strip_prefix('[') {
         Some(six) => {
            six.split_once(']')
               .ok_or_else(|| wrong("has a host without its closing bracket"))?
         },
         None => place.split_at(place.find(':').unwrap_or(place.len())),
      };
      if host.is_empty() {
         return Err(wrong("has no host"));
      }
      let port = match after.strip_prefix(':') {
         Some(port) => port.parse().map_err(|_| wrong("has no valid port"))?,
         None if !after.is_empty() => return Err(wrong("has something behind its host")),
         None if secure => 443,
         None => 80,
      };
      Ok(Self {
         secure,
         host: host.to_owned(),
         port,
         path: if path.is_empty() { "/" } else { path }.to_owned(),
      })
   }

   fn fetch(&self, limit: Duration, parts: &SyncSender<Part>) -> Result<()> {
      let session = Handle::new("WinHttpOpen", unsafe {
         WinHttpOpen(
            wide("Velacord").as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
         )
      })?;
      let wait = i32::try_from(limit.as_millis()).unwrap_or(i32::MAX);
      done("WinHttpSetTimeouts", unsafe {
         WinHttpSetTimeouts(session.0, wait, wait, wait, wait)
      })?;
      let both_kinds = 1_u32;
      unsafe {
         WinHttpSetOption(
            session.0,
            WINHTTP_OPTION_IPV6_FAST_FALLBACK,
            (&raw const both_kinds).cast(),
            size_of_val(&both_kinds) as u32,
         );
      }

      let host = Handle::new("WinHttpConnect", unsafe {
         WinHttpConnect(session.0, wide(&self.host).as_ptr(), self.port, 0)
      })?;
      let request = Handle::new("WinHttpOpenRequest", unsafe {
         WinHttpOpenRequest(
            host.0,
            wide("GET").as_ptr(),
            wide(&self.path).as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            if self.secure { WINHTTP_FLAG_SECURE } else { 0 },
         )
      })?;
      done("WinHttpSendRequest", unsafe {
         WinHttpSendRequest(request.0, ptr::null(), 0, ptr::null(), 0, 0, 0)
      })?;
      done("WinHttpReceiveResponse", unsafe {
         WinHttpReceiveResponse(request.0, ptr::null_mut())
      })?;

      let status = request.number(WINHTTP_QUERY_STATUS_CODE)?;
      if !(200..300).contains(&status) {
         return Err(format!("HTTP {status}").into());
      }
      let size = request.number(WINHTTP_QUERY_CONTENT_LENGTH).ok();
      if parts.send(Ok(Arrived::Size(size.map(u64::from)))).is_err() {
         return Ok(());
      }
      loop {
         let mut part = vec![0; AT_ONCE];
         let mut read = 0;
         done("WinHttpReadData", unsafe {
            WinHttpReadData(
               request.0,
               part.as_mut_ptr().cast(),
               AT_ONCE as u32,
               &raw mut read,
            )
         })?;
         part.truncate(read as usize);
         if part.is_empty() || parts.send(Ok(Arrived::Bytes(part))).is_err() {
            return Ok(());
         }
      }
   }
}

struct Handle(*mut c_void);

impl Handle {
   fn new(step: &str, handle: *mut c_void) -> Result<Self> {
      done(step, i32::from(!handle.is_null())).map(|()| Self(handle))
   }

   fn number(&self, header: u32) -> Result<u32> {
      let mut number = 0_u32;
      let mut size = size_of_val(&number) as u32;
      done("WinHttpQueryHeaders", unsafe {
         WinHttpQueryHeaders(
            self.0,
            header | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&raw mut number).cast(),
            &raw mut size,
            ptr::null_mut(),
         )
      })?;
      Ok(number)
   }
}

impl Drop for Handle {
   fn drop(&mut self) {
      unsafe { WinHttpCloseHandle(self.0) };
   }
}

fn done(step: &str, worked: i32) -> Result<()> {
   if worked != 0 {
      return Ok(());
   }
   let err = io::Error::last_os_error();
   let reason = err
      .raw_os_error()
      .and_then(reason_from_winhttp)
      .unwrap_or_else(|| err.to_string());
   Err(format!("{step}: {reason}").into())
}

fn reason_from_winhttp(code: i32) -> Option<String> {
   if !(12_000..13_000).contains(&code) {
      return None;
   }
   let mut words = [0_u16; 512];
   let length = unsafe {
      FormatMessageW(
         FORMAT_MESSAGE_FROM_HMODULE | FORMAT_MESSAGE_IGNORE_INSERTS,
         GetModuleHandleW(wide("winhttp.dll").as_ptr()),
         code.cast_unsigned(),
         0,
         words.as_mut_ptr(),
         words.len() as u32,
         ptr::null(),
      )
   };
   let words = String::from_utf16_lossy(&words[..length as usize]);
   let words = words.trim_end();
   (!words.is_empty()).then(|| format!("{words} (os error {code})"))
}

#[cfg(test)]
pub mod tests {
   use std::{
      io::Read as _,
      net::TcpListener,
   };

   use super::*;

   pub fn serve(files: Vec<(&'static str, Vec<u8>)>) -> String {
      let server = TcpListener::bind("127.0.0.1:0").unwrap();
      let site = format!("http://{}", server.local_addr().unwrap());
      thread::spawn(move || {
         for mut client in server.incoming().map_while(io::Result::ok) {
            let mut asked = Vec::new();
            let mut some = [0; 1024];
            while !asked.ends_with(b"\r\n\r\n") {
               match client.read(&mut some) {
                  Ok(read @ 1..) => asked.extend_from_slice(&some[..read]),
                  _ => break,
               }
            }
            let asked = String::from_utf8_lossy(&asked).into_owned();
            let path = asked.split(' ').nth(1).unwrap_or_default();
            let (status, body) = match files.iter().find(|(name, _)| *name == path) {
               Some((_, body)) => ("200 OK", body.as_slice()),
               None => ("404 Not Found", &[][..]),
            };
            let head = format!(
               "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
               body.len()
            );
            let _ = client
               .write_all(head.as_bytes())
               .and_then(|()| client.write_all(body));
         }
      });
      site
   }

   #[test]
   fn reads_the_addresses_the_launcher_asks() {
      for (url, secure, host, port, path) in [
         (
            "https://assets.velacord.dev/plugins/phoenix-windows-x86_64.dll",
            true,
            "assets.velacord.dev",
            443,
            "/plugins/phoenix-windows-x86_64.dll",
         ),
         (
            "http://127.0.0.1:8765/a?b=c",
            false,
            "127.0.0.1",
            8765,
            "/a?b=c",
         ),
         ("https://localhost", true, "localhost", 443, "/"),
         ("http://localhost", false, "localhost", 80, "/"),
         ("https://[::1]:8443/x", true, "::1", 8443, "/x"),
         ("https://[::1]/x", true, "::1", 443, "/x"),
      ] {
         let address = Address::read(url).unwrap();
         assert_eq!(
            (address.secure, &*address.host, address.port, &*address.path),
            (secure, host, port, path),
            "{url}"
         );
      }
      for bad in [
         "assets.velacord.dev",
         "ftp://assets.velacord.dev/x",
         "https:///x",
         "https://:80/x",
         "https://a.test?x=1",
         "https://name@a.test/x",
         "https://a.test:x/",
         "https://a.test:70000/",
         "https://[]/x",
         "https://[::1/x",
         "https://[::1]x/x",
         "https://2001:db8::1/x",
      ] {
         assert!(Address::read(bad).is_err(), "{bad}");
      }
   }

   #[test]
   fn a_download_arrives_whole_or_not_at_all() {
      let limit = Duration::from_secs(10);
      let long = (0..300_000_u32)
         .flat_map(u32::to_le_bytes)
         .collect::<Vec<u8>>();
      let site = serve(vec![
         ("/long", long.clone()),
         ("/text", "Grüße".into()),
         ("/none", Vec::new()),
         ("/bytes", vec![0xFF, 0xFE]),
      ]);
      let to = std::env::temp_dir().join(format!("velacord-http-{}", std::process::id()));
      let whole = Some(long.len() as u64);
      let mut steps = Vec::new();
      let mut seen = |got, of| {
         steps.push((got, of));
         Ok(())
      };
      download(&format!("{site}/long"), &to, limit, &mut seen).unwrap();
      assert_eq!(std::fs::read(&to).unwrap(), long);
      assert!(steps.is_sorted() && steps.iter().all(|&(_, of)| of == whole));
      assert_eq!(steps.last(), Some(&(long.len() as u64, whole)));
      let stop = &mut |_, _| Err("closed".into());
      let stopped = download(&format!("{site}/long"), &to, limit, stop).unwrap_err();
      assert_eq!(stopped.to_string(), "closed");
      std::fs::remove_file(&to).unwrap();

      assert_eq!(text(&format!("{site}/text"), limit).unwrap(), "Grüße");
      assert_eq!(text(&format!("{site}/none"), limit).unwrap(), "");
      assert!(text(&format!("{site}/bytes"), limit).is_err());
      let missing = text(&format!("{site}/missing"), limit).unwrap_err();
      assert_eq!(missing.to_string(), format!("{site}/missing: HTTP 404"));
      let nobody = text("http://127.0.0.1:1/x", limit).unwrap_err();
      assert!(nobody.to_string().contains("(os error 12029)"), "{nobody}");
      let url = format!("{site}/long");
      assert!(get(&url, limit, long.len(), |_, _| Ok(())).is_ok());
      assert!(get(&url, limit, long.len() - 1, |_, _| Ok(())).is_err());
   }

   #[test]
   fn a_silent_server_is_left_after_the_time_given() {
      let server = TcpListener::bind("127.0.0.1:0").unwrap();
      let url = format!("http://{}/x", server.local_addr().unwrap());
      let started = Instant::now();
      let late = text(&url, Duration::from_millis(400)).unwrap_err();
      assert_eq!(late.to_string(), format!("{url} needed longer than 0.4 s"));
      assert!(started.elapsed() < Duration::from_secs(3));
   }
}
