use std::{
   ffi::c_int,
   io::{
      self,
      Read as _,
   },
   os::{
      fd::AsRawFd as _,
      unix::{
         fs::FileTypeExt as _,
         net::UnixStream,
      },
   },
   path::{
      Path,
      PathBuf,
   },
   time::{
      Duration,
      Instant,
   },
};

use super::SLOTS;

const WRITE_WAIT: Duration = Duration::from_secs(5);

pub struct Pipe(UnixStream);

impl Pipe {
   pub fn ours() -> Option<Self> {
      Self::among(&folders())
   }

   fn among(folders: &[PathBuf]) -> Option<Self> {
      folders
         .iter()
         .flat_map(|folder| (0..SLOTS).map(move |slot| folder.join(format!("discord-ipc-{slot}"))))
         .find_map(|path| Self::open(&path))
   }

   fn open(path: &Path) -> Option<Self> {
      if !std::fs::metadata(path).is_ok_and(|found| found.file_type().is_socket()) {
         return None;
      }
      let stream = UnixStream::connect(path).ok()?;
      if peer(&stream) != i32::try_from(std::process::id()).ok() {
         return None;
      }
      stream.set_write_timeout(Some(WRITE_WAIT)).ok()?;
      #[cfg(target_os = "macos")]
      if !keep_signals_quiet(&stream) {
         return None;
      }
      Some(Self(stream))
   }

   pub fn write_all(&self, bytes: &[u8]) -> bool {
      #[cfg(target_os = "macos")]
      const FLAGS: c_int = 0;
      #[cfg(not(target_os = "macos"))]
      const FLAGS: c_int = libc::MSG_NOSIGNAL;
      let mut at = 0;
      while at < bytes.len() {
         let rest = &bytes[at..];
         let sent = unsafe {
            libc::send(
               self.0.as_raw_fd(),
               rest.as_ptr().cast(),
               rest.len(),
               FLAGS,
            )
         };
         match usize::try_from(sent) {
            Ok(0) => return false,
            Ok(sent) => at += sent,
            Err(_) if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {},
            Err(_) => return false,
         }
      }
      true
   }

   pub fn read_exact(&self, out: &mut [u8], deadline: Instant) -> bool {
      let mut at = 0;
      while at < out.len() {
         let left = deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1));
         if self.0.set_read_timeout(Some(left)).is_err() {
            return false;
         }
         match (&self.0).read(&mut out[at..]) {
            Ok(0) => return false,
            Ok(read) => at += read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted && Instant::now() < deadline => {},
            Err(_) => return false,
         }
      }
      true
   }

   fn peek(&self) -> isize {
      let mut byte = 0_u8;
      unsafe {
         libc::recv(
            self.0.as_raw_fd(),
            (&raw mut byte).cast(),
            1,
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
         )
      }
   }

   pub fn waiting(&self) -> bool {
      self.peek() > 0
   }

   pub fn alive(&self) -> bool {
      match self.peek() {
         0 => false,
         seen if seen > 0 => true,
         _ => {
            matches!(
               io::Error::last_os_error().kind(),
               io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            )
         },
      }
   }
}

fn folders() -> Vec<PathBuf> {
   let mut found = Vec::new();
   for folder in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
      .into_iter()
      .filter_map(std::env::var_os)
      .map(PathBuf::from)
      .chain(Some(PathBuf::from("/tmp")))
   {
      if folder.is_absolute() && !found.contains(&folder) {
         found.push(folder);
      }
   }
   found
}

fn option<T>(stream: &UnixStream, level: c_int, name: c_int, mut value: T) -> Option<T> {
   let mut size = libc::socklen_t::try_from(size_of::<T>()).ok()?;
   let done = unsafe {
      libc::getsockopt(
         stream.as_raw_fd(),
         level,
         name,
         (&raw mut value).cast(),
         &raw mut size,
      )
   };
   (done == 0 && size as usize == size_of::<T>()).then_some(value)
}

#[cfg(target_os = "linux")]
fn peer(stream: &UnixStream) -> Option<i32> {
   let nobody = libc::ucred { pid: 0, uid: 0, gid: 0 };
   option(stream, libc::SOL_SOCKET, libc::SO_PEERCRED, nobody).map(|peer| peer.pid)
}

#[cfg(target_os = "macos")]
fn peer(stream: &UnixStream) -> Option<i32> {
   option(stream, libc::SOL_LOCAL, libc::LOCAL_PEERPID, 0)
}

#[cfg(target_os = "macos")]
fn keep_signals_quiet(stream: &UnixStream) -> bool {
   let on: c_int = 1;
   let Ok(size) = libc::socklen_t::try_from(size_of::<c_int>()) else {
      return false;
   };
   let done = unsafe {
      libc::setsockopt(
         stream.as_raw_fd(),
         libc::SOL_SOCKET,
         libc::SO_NOSIGPIPE,
         (&raw const on).cast(),
         size,
      )
   };
   done == 0
}

#[cfg(test)]
mod tests {
   use std::{
      io::Write as _,
      os::unix::net::UnixListener,
      thread,
   };

   use serde_json::json;

   use super::*;

   #[test]
   fn takes_our_own_socket_and_reads_the_answer() {
      let folder = std::env::temp_dir().join(format!("velacord-ipc-{}", std::process::id()));
      std::fs::create_dir_all(&folder).unwrap();
      let path = folder.join("discord-ipc-3");
      let _ = std::fs::remove_file(&path);
      let listener = UnixListener::bind(&path).unwrap();
      let server = thread::spawn(move || {
         let (mut client, _) = listener.accept().unwrap();
         let mut head = [0_u8; 8];
         client.read_exact(&mut head).unwrap();
         let (op, len) = super::super::unframe_head(head).unwrap();
         let mut body = vec![0_u8; len];
         client.read_exact(&mut body).unwrap();
         client
            .write_all(&super::super::frame(1, &json!({ "evt": "READY" })))
            .unwrap();
         op
      });
      let pipe = Pipe::among(&[folder.clone()]).expect("our socket");
      assert!(!pipe.waiting());
      assert!(pipe.write_all(&super::super::frame(0, &json!({ "v": 1 }))));
      let mut head = [0_u8; 8];
      assert!(pipe.read_exact(&mut head, Instant::now() + Duration::from_secs(5)));
      assert_eq!(server.join().unwrap(), 0);
      let (op, len) = super::super::unframe_head(head).unwrap();
      let mut body = vec![0_u8; len];
      assert!(pipe.read_exact(&mut body, Instant::now() + Duration::from_secs(5)));
      assert_eq!((op, body.as_slice()), (1, br#"{"evt":"READY"}"#.as_slice()));
      assert!(!pipe.read_exact(&mut head, Instant::now() + Duration::from_secs(1)));
      let _ = std::fs::remove_dir_all(folder);
   }
}
