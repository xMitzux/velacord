use std::{
   fs,
   io::{
      self,
      BufReader,
      Write as _,
   },
   net::{
      Ipv4Addr,
      SocketAddr,
      TcpListener,
      TcpStream,
   },
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Mutex,
      OnceLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
   thread,
   time::Duration,
};

use super::{
   guard::{
      self,
      TOKEN,
      random_token,
   },
   http::{
      self,
      Request,
   },
   routes,
};
use crate::shared::held;

const PORT: u16 = 4242;
const MORE_PORTS: u16 = 10;
const PATIENCE: Duration = Duration::from_secs(15);
const LOOK_AGAIN: Duration = Duration::from_millis(100);

static WANTED: AtomicBool = AtomicBool::new(false);
static ADDRESS: Mutex<Option<SocketAddr>> = Mutex::new(None);
static TOKEN_FILE: OnceLock<PathBuf> = OnceLock::new();

#[must_use]
pub fn enabled() -> bool {
   WANTED.load(Ordering::Relaxed)
}

pub fn set_flag(on: bool) {
   WANTED.store(on, Ordering::Relaxed);
   if on {
      return;
   }
   crate::traffic::clear();
   let address = *held(&ADDRESS);
   if let Some(address) = address
      && let Err(error) = TcpStream::connect_timeout(&address, LOOK_AGAIN)
   {
      log::warn!("remote shell: stopping: {error}");
   }
}

pub fn set_enabled(on: bool) {
   set_flag(on);
   ensure_started();
}

pub fn ensure_started() {
   let mut address = held(&ADDRESS);
   if !enabled() || address.is_some() {
      return;
   }
   let (listener, at) = match listen() {
      Ok(listening) => listening,
      Err(error) => {
         log::error!("remote shell: bind 127.0.0.1 failed: {error}");
         return;
      },
   };
   *address = Some(at);
   drop(address);
   save_token();
   log::info!("debug shell listening on http://{at}");
   thread::spawn(move || serve(listener));
}

fn listen() -> io::Result<(TcpListener, SocketAddr)> {
   let bind = |port| TcpListener::bind((Ipv4Addr::LOCALHOST, port));
   let usual = (PORT..=PORT + MORE_PORTS).find_map(|port| bind(port).ok());
   let listener = usual.map_or_else(|| bind(0), Ok)?;
   let address = listener.local_addr()?;
   Ok((listener, address))
}

fn serve(listener: TcpListener) {
   loop {
      let visitor = listener.accept();
      let mut address = held(&ADDRESS);
      if !enabled() {
         drop(listener);
         *address = None;
         break;
      }
      drop(address);
      match visitor {
         Ok((stream, _)) => {
            thread::spawn(move || {
               if let Err(error) = talk(&stream) {
                  log::debug!("remote shell: {error}");
               }
            });
         },
         Err(error) => {
            log::warn!("remote shell accept: {error}");
            thread::sleep(LOOK_AGAIN);
         },
      }
   }
   log::info!("remote shell stopped");
}

fn talk(mut stream: &TcpStream) -> io::Result<()> {
   stream.set_read_timeout(Some(PATIENCE))?;
   stream.set_write_timeout(Some(PATIENCE))?;
   let port = stream.local_addr()?.port();
   let request = Request::read(&mut BufReader::new(stream))?;
   let (cookie, reply) = match guard::check(&request, port) {
      Ok(cookie) => (cookie, routes::reply(&request)),
      Err(refused) => (None, refused),
   };
   http::answer(&mut stream, &reply, cookie.as_deref())
}

#[must_use]
pub fn dashboard_url() -> String {
   let address = *held(&ADDRESS);
   let address = address.unwrap_or_else(|| (Ipv4Addr::LOCALHOST, PORT).into());
   let token = TOKEN.get().map(|token| format!("?token={token}"));
   format!("http://{address}/ui{}", token.unwrap_or_default())
}

pub fn require_token(file: &Path) {
   TOKEN.get_or_init(random_token);
   TOKEN_FILE.get_or_init(|| file.to_owned());
   save_token();
}

fn save_token() {
   let address = *held(&ADDRESS);
   let Some(((token, file), address)) = TOKEN.get().zip(TOKEN_FILE.get()).zip(address) else {
      return;
   };
   let file = token_file(file, address.port());
   if let Err(error) = write_for_owner(&file, token) {
      log::warn!("remote shell: writing {}: {error}", file.display());
   }
}

fn token_file(usual: &Path, port: u16) -> PathBuf {
   if port == PORT {
      return usual.to_owned();
   }
   let mut name = usual.as_os_str().to_owned();
   name.push(format!("-{port}"));
   name.into()
}

fn write_for_owner(file: &Path, text: &str) -> io::Result<()> {
   let mut options = fs::File::options();
   options.write(true).create(true).truncate(true);
   #[cfg(unix)]
   {
      use std::os::unix::fs::OpenOptionsExt as _;

      let gone = fs::remove_file(file);
      gone.or_else(|error| {
         let was_missing = error.kind() == io::ErrorKind::NotFound;
         was_missing.then_some(()).ok_or(error)
      })?;
      options.mode(0o600);
   }
   options.open(file)?.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_second_discord_keeps_its_token_in_its_own_file() {
      let usual = Path::new("data").join("debug-shell-token");
      assert_eq!(token_file(&usual, PORT), usual);
      let second = Path::new("data").join("debug-shell-token-4243");
      assert_eq!(token_file(&usual, 4243), second);
   }
}
