use std::{
   collections::HashMap,
   io::{
      self,
      Read,
      Write,
   },
   net::{
      Ipv4Addr,
      Shutdown,
      TcpListener,
      TcpStream,
   },
   str,
   sync::{
      LazyLock,
      Mutex,
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::remote::random_token;

use crate::switches::locked;

const PATIENCE: Duration = Duration::from_secs(2);
const KEPT_FOR: Duration = Duration::from_secs(60);
const MOST_KEPT: usize = 64;
const LONGEST_HEAD: u64 = 64 << 10;
const NOT_FOUND: &str = r#"{"message": "404: Not Found", "code": 0}"#;

struct Answer {
   status: u16,
   body:   Vec<u8>,
   since:  Instant,
}

impl Answer {
   fn new(status: u16, body: Vec<u8>) -> Self {
      Self {
         status,
         body,
         since: Instant::now(),
      }
   }
}

static ANSWERS: LazyLock<Mutex<HashMap<String, Answer>>> = LazyLock::new(Mutex::default);

fn port() -> Option<u16> {
   static PORT: LazyLock<Option<u16>> = LazyLock::new(|| {
      open()
         .inspect_err(|err| log::error!("commands: no local 404 listener: {err}"))
         .ok()
   });
   *PORT
}

fn open() -> io::Result<u16> {
   let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
   let port = listener.local_addr()?.port();
   let serve = move || {
      for stream in listener.incoming().flatten() {
         thread::spawn(move || {
            if let Err(err) = answer(stream) {
               log::debug!("commands: a local answer was not read: {err}");
            }
         });
      }
   };
   thread::Builder::new()
      .name("velacord-404".to_owned())
      .spawn(serve)?;
   Ok(port)
}

pub fn missing() -> Option<String> {
   Some(format!("http://127.0.0.1:{}/0", port()?))
}

pub fn answering<T>(
   status: u16,
   body: Vec<u8>,
   send_to: impl FnOnce(&str) -> Option<T>,
) -> Option<T> {
   let token = random_token();
   let url = format!("http://127.0.0.1:{}/s/{token}", port()?);
   let mut answers = locked(&ANSWERS);
   answers.retain(|_, answer| answer.since.elapsed() < KEPT_FOR);
   if answers.len() >= MOST_KEPT {
      log::error!("discord onRequest: {MOST_KEPT} synthetic responses already wait");
      return None;
   }
   answers.insert(token.clone(), Answer::new(status, body));
   drop(answers);
   let sent = send_to(&url);
   if sent.is_none() {
      locked(&ANSWERS).remove(&token);
   }
   sent
}

fn asked(head: &[u8]) -> Option<Answer> {
   let line = str::from_utf8(head.split(|&byte| byte == b'\r').next()?).ok()?;
   let token = line.split(' ').nth(1)?.strip_prefix("/s/")?;
   locked(&ANSWERS).remove(token)
}

fn answer(mut stream: TcpStream) -> io::Result<()> {
   stream.set_read_timeout(Some(PATIENCE))?;
   stream.set_write_timeout(Some(PATIENCE))?;
   let mut head = Vec::new();
   let mut chunk = [0; 4096];
   while (head.len() as u64) < LONGEST_HEAD && !head.windows(4).any(|end| end == b"\r\n\r\n") {
      match stream.read(&mut chunk)? {
         0 => return Ok(()),
         read => head.extend_from_slice(&chunk[..read]),
      }
   }
   let Answer { status, body, .. } =
      asked(&head).unwrap_or_else(|| Answer::new(404, NOT_FOUND.into()));
   write!(
      stream,
      "HTTP/1.1 {status} \r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: \
       close\r\n\r\n",
      body.len()
   )?;
   stream.write_all(&body)?;
   stream.shutdown(Shutdown::Write)?;
   io::copy(&mut stream.take(LONGEST_HEAD), &mut io::sink())?;
   Ok(())
}

#[cfg(test)]
mod tests {
   use super::*;

   fn ask(url: &str) -> String {
      let (host, path) = url
         .strip_prefix("http://")
         .unwrap()
         .split_once('/')
         .unwrap();
      let mut stream = TcpStream::connect(host).unwrap();
      write!(stream, "GET /{path} HTTP/1.1\r\nhost: {host}\r\n\r\n").unwrap();
      let mut answer = String::new();
      stream.read_to_string(&mut answer).unwrap();
      answer
   }

   #[test]
   fn an_answer_is_given_once() {
      let url = answering(201, b"{\"id\":1}".to_vec(), |url| Some(url.to_owned())).unwrap();
      let first = ask(&url);
      assert!(first.starts_with("HTTP/1.1 201 "), "{first}");
      assert!(first.contains("content-length: 8\r\n"), "{first}");
      assert!(first.ends_with("\r\n\r\n{\"id\":1}"), "{first}");
      assert!(ask(&url).starts_with("HTTP/1.1 404 "));
   }

   #[test]
   fn everything_else_is_missing() {
      let answer = ask(&missing().unwrap());
      assert!(answer.starts_with("HTTP/1.1 404 "), "{answer}");
      assert!(answer.ends_with(NOT_FOUND), "{answer}");
   }

   #[test]
   fn an_unsent_answer_is_not_kept() {
      let mut token = String::new();
      let sent = answering(200, Vec::new(), |url| {
         url.rsplit('/').next().unwrap().clone_into(&mut token);
         None::<()>
      });
      assert!(sent.is_none());
      assert!(!locked(&ANSWERS).contains_key(&token));
   }
}
