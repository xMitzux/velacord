use std::{
   io::{
      self,
      BufReader,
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
      fresh_token,
   },
   http::{
      self,
      Request,
   },
   routes,
};
use crate::{
   shared::held,
   whole_file,
};

const PORT: u16 = 4242;
const MORE_PORTS: u16 = 10;
const PATIENCE: Duration = Duration::from_secs(15);
const TRY_AGAIN_AFTER: Duration = Duration::from_millis(100);

static WANTED: AtomicBool = AtomicBool::new(false);
static ADDRESS: Mutex<Option<SocketAddr>> = Mutex::new(None);
static FILE_WITH_TOKEN: OnceLock<PathBuf> = OnceLock::new();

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
      && let Err(error) = TcpStream::connect_timeout(&address, TRY_AGAIN_AFTER)
   {
      log::warn!("remote shell: stopping: {error}");
   }
}

pub fn set_enabled(on: bool) {
   set_flag(on);
   start_if_needed();
}

pub fn start_if_needed() {
   let mut address = held(&ADDRESS);
   if !enabled() || address.is_some() {
      return;
   }
   match listen() {
      Ok((listener, at)) => {
         *address = Some(at);
         drop(address);
         save_token();
         log::info!("debug shell: open at http://{at}");
         thread::spawn(move || serve(listener));
      },
      Err(error) => log::error!("debug shell: 127.0.0.1 can't be opened: {error}"),
   }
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
            log::warn!("debug shell: a connection failed: {error}");
            thread::sleep(TRY_AGAIN_AFTER);
         },
      }
   }
   log::info!("debug shell: closed");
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
pub fn link_to_dashboard() -> String {
   let address = *held(&ADDRESS);
   let address = address.unwrap_or_else(|| (Ipv4Addr::LOCALHOST, PORT).into());
   let token = TOKEN.get().map(|token| format!("?token={token}"));
   format!("http://{address}/ui{}", token.unwrap_or_default())
}

pub fn check_token(file: &Path) {
   TOKEN.get_or_init(fresh_token);
   FILE_WITH_TOKEN.get_or_init(|| file.to_owned());
   save_token();
}

fn save_token() {
   let address = *held(&ADDRESS);
   let Some(((token, file), address)) = TOKEN.get().zip(FILE_WITH_TOKEN.get()).zip(address) else {
      return;
   };
   let file = file_with_token(file, address.port());
   if let Err(error) = whole_file::replace(&file, token.as_bytes()) {
      log::warn!("debug shell: {} can't be written: {error}", file.display());
   }
}

fn file_with_token(usual: &Path, port: u16) -> PathBuf {
   if port == PORT {
      return usual.to_owned();
   }
   let mut name = usual.as_os_str().to_owned();
   name.push(format!("-{port}"));
   name.into()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_second_discord_keeps_its_token_in_its_own_file() {
      let usual = Path::new("data").join("debug-shell-token");
      assert_eq!(file_with_token(&usual, PORT), usual);
      let second = Path::new("data").join("debug-shell-token-4243");
      assert_eq!(file_with_token(&usual, 4243), second);
   }
}
