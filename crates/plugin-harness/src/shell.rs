use std::{
   io::{
      Read as _,
      Write as _,
   },
   net::TcpStream,
   time::Duration,
};

use misstep::{
   Result,
   ResultExt as _,
   ensure,
};
use serde::{
   Deserialize,
   de::DeserializeOwned,
};
use serde_json::Value;

const PATIENCE: Duration = Duration::from_secs(40);

#[derive(Deserialize)]
pub struct Plugin {
   pub name:    String,
   pub enabled: bool,
   pub error:   Option<String>,
}

#[derive(Clone, Copy)]
pub struct Shell<'a> {
   pub address: &'a str,
   pub token:   &'a str,
}

impl Shell<'_> {
   pub fn ask(&self, method: &str, path: &str, body: &[u8]) -> Result<String> {
      self
         .try_ask(method, path, body)
         .with_context(|| path.to_owned())
   }

   fn try_ask(&self, method: &str, path: &str, body: &[u8]) -> Result<String> {
      let Self { address, token } = self;
      let mut stream = TcpStream::connect(address)?;
      stream.set_read_timeout(Some(PATIENCE))?;
      let head = [
         format!("{method} {path} HTTP/1.1"),
         format!("Host: {address}"),
         format!("X-Velacord-Token: {token}"),
         format!("Content-Length: {}", body.len()),
         "Connection: close\r\n\r\n".to_owned(),
      ];
      stream.write_all(head.join("\r\n").as_bytes())?;
      stream.write_all(body)?;
      let mut answer = Vec::new();
      stream.read_to_end(&mut answer)?;

      let answer = String::from_utf8_lossy(&answer);
      let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
      let status = head.lines().next().unwrap_or_default();
      ensure!(
         status.split(' ').nth(1) == Some("200"),
         "the debug shell answered {status:?}"
      );
      Ok(body.to_owned())
   }

   pub fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
      let answer = self.ask("GET", path, &[])?;
      serde_json::from_str(&answer).ok().map_or_else(
         || misstep::bail!("{path}: that is not the JSON expected"),
         Ok,
      )
   }

   pub fn post(&self, path: &str, body: &Value) -> Result<String> {
      self.ask("POST", path, body.to_string().as_bytes())
   }

   pub fn command(&self, request: &Value) -> Result<String> {
      self.post("/commands", request)
   }

   pub fn plugins(&self) -> Result<Vec<Plugin>> {
      self.get("/plugins")
   }
}
