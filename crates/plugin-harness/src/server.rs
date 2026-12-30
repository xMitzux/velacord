use std::{
   collections::HashMap,
   fs,
   io::{
      self,
      BufRead,
      BufReader,
      Read as _,
      Write as _,
   },
   net::{
      TcpListener,
      TcpStream,
   },
   path::Path,
   sync::{
      Arc,
      Mutex,
      MutexGuard,
      PoisonError,
   },
   thread,
   time::{
      SystemTime,
      UNIX_EPOCH,
   },
};

use serde_json::{
   Value,
   json,
};

use crate::{
   socket::{
      self,
      Sender,
   },
   world::{
      ME,
      World,
      username,
   },
};

const HEARTBEAT_MS: u32 = 41_250;
const LONGEST_BODY: u64 = 128 * 1024;

const DISPATCH: u8 = 0;
const HEARTBEAT: u64 = 1;
const IDENTIFY: u64 = 2;
const HELLO: u8 = 10;
const HEARTBEAT_TAKEN: u8 = 11;
const HEARTBEAT_WITH_SESSION: u64 = 40;

struct Request {
   method:  String,
   target:  String,
   headers: HashMap<String, String>,
}

impl Request {
   fn read(from: &mut impl BufRead) -> io::Result<Self> {
      let mut line = String::new();
      from.read_line(&mut line)?;
      let mut words = line.split_whitespace().map(str::to_owned);
      let method = words.next().unwrap_or_default();
      let target = words.next().unwrap_or_default();

      let mut headers = HashMap::new();
      loop {
         line.clear();
         if from.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
         }
         if line.trim().is_empty() {
            break;
         }
         if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
         }
      }
      Ok(Self {
         method,
         target,
         headers,
      })
   }

   fn header(&self, name: &str) -> Option<&str> {
      self.headers.get(name).map(String::as_str)
   }

   fn path(&self) -> &str {
      self.target.split('?').next().unwrap_or_default()
   }

   fn text(&self, from: &mut impl BufRead) -> io::Result<String> {
      let len = self
         .header("content-length")
         .and_then(|len| len.parse::<u64>().ok());
      let mut body = Vec::new();
      from
         .take(len.unwrap_or(0).min(LONGEST_BODY))
         .read_to_end(&mut body)?;
      Ok(String::from_utf8_lossy(&body).into_owned())
   }
}

fn reply(to: &mut TcpStream, body: Option<&Value>) -> io::Result<()> {
   let (status, body) = body.map_or_else(
      || {
         (
            "404 Not Found",
            json!({ "message": "404: Not Found", "code": 0 }).to_string(),
         )
      },
      |body| ("200 OK", body.to_string()),
   );
   let head = [
      format!("HTTP/1.1 {status}"),
      "Content-Type: application/json".to_owned(),
      format!("Content-Length: {}", body.len()),
      "Connection: close\r\n\r\n".to_owned(),
   ];
   to.write_all((head.join("\r\n") + &body).as_bytes())
}

type Listener = Arc<Mutex<Sender<TcpStream>>>;

#[derive(Default)]
struct Listeners {
   all:    Vec<Listener>,
   pushed: u32,
}

impl Listeners {
   fn push(&mut self, name: &str, event: &Value) {
      self.pushed += 1;
      let at = self.pushed + 1;
      let frame = json!({ "op": DISPATCH, "t": name, "s": at, "d": event });
      self
         .all
         .retain(|listener| locked(listener).send(&frame).is_ok());
   }
}

struct Discord {
   world:     Mutex<World>,
   listeners: Mutex<Listeners>,
   server:    u64,
   channel:   u64,
   friend:    u64,
}

fn locked<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
   shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Discord {
   fn new() -> Self {
      let mut world = World::default();
      let server = world.with_new_server();
      let channel = world.with_new_channel(server);
      let friend = world.add_person();
      world.add_member(server, friend);
      world.say(channel, friend, "hello from the harness");
      Self {
         world: Mutex::new(world),
         listeners: Mutex::default(),
         server,
         channel,
         friend,
      }
   }

   fn serve(&self, mut stream: TcpStream) -> io::Result<()> {
      let mut from = BufReader::new(stream.try_clone()?);
      let request = Request::read(&mut from)?;
      if let Some(key) = request.header("sec-websocket-key")
         && request.target.contains("compress=zstd-stream")
      {
         let accept = socket::accept(key);
         let head = [
            "HTTP/1.1 101 Switching Protocols",
            "Upgrade: websocket",
            "Connection: Upgrade",
            &format!("Sec-WebSocket-Accept: {accept}\r\n\r\n"),
         ];
         stream.write_all(head.join("\r\n").as_bytes())?;
         return self.gateway(&mut from, stream);
      }
      let answer = match request.path().strip_prefix("/harness/") {
         Some(wish) => {
            let text = request.text(&mut from)?;
            self.wish(&request.method, wish, &text)
         },
         None => self.api(&request),
      };
      reply(&mut stream, answer.as_ref())
   }

   fn api(&self, request: &Request) -> Option<Value> {
      if request.method != "GET" {
         return None;
      }
      let path = request.path().strip_prefix("/api/v9/")?;
      let world = locked(&self.world);
      match path.split('/').collect::<Vec<&str>>()[..] {
         ["users", "@me"] => Some(world.me()),
         ["channels", channel, "messages"] => Some(world.messages(channel.parse().ok()?)),
         _ => None,
      }
   }

   fn wish(&self, method: &str, wish: &str, text: &str) -> Option<Value> {
      if (method, wish) == ("GET", "channel") {
         return Some(json!({ "server": self.server, "channel": self.channel }));
      }
      if method != "POST" {
         return None;
      }
      let mut world = locked(&self.world);
      let (name, event) = match wish {
         "say" => {
            (
               "MESSAGE_CREATE",
               world.said(self.channel, self.friend, text)?,
            )
         },
         "edit" => ("MESSAGE_UPDATE", world.edited(text)?),
         "delete" => ("MESSAGE_DELETE", world.deleted()?),
         _ => return None,
      };
      drop(world);
      let id = event["id"].as_str()?.parse::<u64>().ok()?;
      locked(&self.listeners).push(name, &event);
      Some(json!({ "id": id }))
   }

   fn gateway(&self, from: &mut impl BufRead, stream: TcpStream) -> io::Result<()> {
      let listener = Arc::new(Mutex::new(Sender::new(stream)));
      let hello = json!({ "op": HELLO, "d": { "heartbeat_interval": HEARTBEAT_MS } });
      locked(&listener).send(&hello)?;
      locked(&self.listeners).all.push(Arc::clone(&listener));

      loop {
         let (kind, content) = socket::read(from)?;
         if kind == socket::CLOSE {
            return Ok(());
         }
         let sent = serde_json::from_slice::<Value>(&content).unwrap_or_default();
         let answer = match sent["op"].as_u64() {
            Some(HEARTBEAT | HEARTBEAT_WITH_SESSION) => json!({ "op": HEARTBEAT_TAKEN }),
            Some(IDENTIFY) => {
               let ready = locked(&self.world).ready();
               json!({ "op": DISPATCH, "t": "READY", "s": 1, "d": ready })
            },
            _ => continue,
         };
         locked(&listener).send(&answer)?;
      }
   }
}

pub fn serve(address: &str) -> io::Result<()> {
   serve_on(&TcpListener::bind(address)?)
}

fn serve_on(listener: &TcpListener) -> io::Result<()> {
   let discord = Arc::new(Discord::new());
   for stream in listener.incoming() {
      let (stream, discord) = (stream?, Arc::clone(&discord));
      thread::spawn(move || {
         if let Err(err) = discord.serve(stream) {
            eprintln!("a connection ended: {err}");
         }
      });
   }
   Ok(())
}

pub fn log_on(data: &Path) -> io::Result<()> {
   let account = json!({
      "id": ME.to_string(),
      "username": username(ME),
      "discriminator": null,
      "global_name": null,
      "avatar": null,
   });
   let now = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map_err(io::Error::other)?;
   let now = u64::try_from(now.as_millis()).map_err(io::Error::other)?;
   let session = json!({ "user_id": ME.to_string(), "server_time_ms": now });
   fs::write(data.join("accounts.json"), json!([account]).to_string())?;
   fs::write(data.join("session.json"), session.to_string())
}

#[cfg(test)]
mod tests {
   use super::*;

   fn ask(address: &str, request: &str) -> (String, Value) {
      let mut stream = TcpStream::connect(address).unwrap();
      stream.write_all(request.as_bytes()).unwrap();
      let mut answer = String::new();
      stream.read_to_string(&mut answer).unwrap();
      let (head, body) = answer.split_once("\r\n\r\n").unwrap();
      let status = head.lines().next().unwrap().to_owned();
      (status, serde_json::from_str(body).unwrap())
   }

   fn block(from: &mut impl io::Read, opening: usize) -> Value {
      let mut head = [0; 2];
      from.read_exact(&mut head).unwrap();
      let mut wide = [0; 2];
      if head[1] == 126 {
         from.read_exact(&mut wide).unwrap();
      }
      let mut start = vec![0; opening + 3];
      from.read_exact(&mut start).unwrap();
      let size = &start[opening..];
      let len = u32::from_le_bytes([size[0], size[1], size[2], 0]) >> 3;
      let mut text = vec![0; len as usize];
      from.read_exact(&mut text).unwrap();
      serde_json::from_slice(&text).unwrap()
   }

   #[test]
   fn a_client_signs_in_reads_and_hears_what_is_said() {
      let listener = TcpListener::bind("127.0.0.1:0").unwrap();
      let address = listener.local_addr().unwrap().to_string();
      thread::spawn(move || serve_on(&listener));

      let mut socket = TcpStream::connect(&address).unwrap();
      let upgrade = "GET /?v=9&compress=zstd-stream HTTP/1.1\r\nSec-WebSocket-Key: \
                     dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";
      socket.write_all(upgrade.as_bytes()).unwrap();
      let mut from = BufReader::new(socket.try_clone().unwrap());
      let mut head = String::new();
      while !head.ends_with("\r\n\r\n") {
         assert_ne!(from.read_line(&mut head).unwrap(), 0);
      }
      assert!(head.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="), "{head}");
      assert_eq!(block(&mut from, 6)["op"], 10);

      socket.write_all(&[0x81, 0x80 | 8, 0, 0, 0, 0]).unwrap();
      socket.write_all(br#"{"op":2}"#).unwrap();
      let ready = block(&mut from, 0);
      assert_eq!(
         (&ready["t"], &ready["d"]["user"]["id"]),
         (&json!("READY"), &json!("1"))
      );
      assert_eq!(
         ready["d"]["guilds"][0]["channels"][0]["last_message_id"],
         "2000000"
      );

      let say = "POST /harness/say HTTP/1.1\r\nContent-Length: 2\r\n\r\nhi";
      assert_eq!(ask(&address, say).1, json!({ "id": 2_000_001 }));
      let heard = block(&mut from, 0);
      assert_eq!(
         (&heard["t"], &heard["s"]),
         (&json!("MESSAGE_CREATE"), &json!(2))
      );
      assert_eq!(
         (&heard["d"]["content"], &heard["d"]["guild_id"]),
         (&json!("hi"), &json!("1000000"))
      );

      let (_, messages) = ask(
         &address,
         "GET /api/v9/channels/1000001/messages?limit=50 HTTP/1.1\r\n\r\n",
      );
      assert_eq!(
         (&messages[0]["content"], messages.as_array().unwrap().len()),
         (&json!("hi"), 2)
      );
      let (status, _) = ask(&address, "GET /api/v9/nothing HTTP/1.1\r\n\r\n");
      assert_eq!(status, "HTTP/1.1 404 Not Found");
   }
}
