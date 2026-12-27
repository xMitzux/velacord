use std::{
   io::{
      self,
      Read as _,
      Write as _,
   },
   net::TcpStream,
   thread,
   time::Duration,
};

use phoenix_runtime::{
   Chosen,
   MountSlot,
};
use serde::{
   Deserialize,
   Serialize,
};

use crate::discord::{
   self,
   Reply,
};

#[derive(Debug, flub::Error)]
pub enum Error {
   #[error("{path}: {source}")]
   Io { path: String, source: io::Error },
   #[error("{path}: the debug shell answered {status}")]
   Status { path: String, status: String },
   #[error("{path}: the debug shell's answer is not the JSON expected")]
   Shape { path: String },
   #[error("buttons are pressed only on the harness's account, and this one is in server {server}")]
   Real { server: String },
   #[error("{what} did not happen in {seconds} seconds")]
   Never { what: &'static str, seconds: u64 },
   #[error("the test server is not set up: {missing}")]
   Fixture { missing: String },
}

#[derive(Default)]
pub struct Report {
   pub failures: Vec<String>,
   pub notes:    Vec<String>,
}

impl Report {
   pub fn take(&mut self, other: Self) {
      self.failures.extend(other.failures);
      self.notes.extend(other.notes);
   }
}

#[derive(Deserialize)]
struct Patch {
   name:  String,
   error: Option<String>,
}

#[derive(Deserialize)]
struct Health {
   patches: Vec<Patch>,
}

#[derive(Deserialize)]
pub struct Plugin {
   name:        String,
   pub enabled: bool,
   pub error:   Option<String>,
}

const CROWD: usize = 12;

const WAIT: Duration = Duration::from_secs(40);

pub fn ask(
   shell: &str,
   token: &str,
   method: &str,
   path: &str,
   body: &[u8],
) -> Result<String, Error> {
   let failed = |source| {
      Error::Io {
         path: path.to_owned(),
         source,
      }
   };
   let mut stream = TcpStream::connect(shell).map_err(failed)?;
   stream.set_read_timeout(Some(WAIT)).map_err(failed)?;
   write!(
      stream,
      "{method} {path} HTTP/1.1\r\nHost: {shell}\r\nX-Velacord-Token: {token}\r\nContent-Length: \
       {}\r\nConnection: close\r\n\r\n",
      body.len()
   )
   .map_err(failed)?;
   stream.write_all(body).map_err(failed)?;
   let mut answer = Vec::new();
   stream.read_to_end(&mut answer).map_err(failed)?;

   let answer = String::from_utf8_lossy(&answer);
   let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
   let status = head.lines().next().unwrap_or_default();
   if status.split(' ').nth(1) != Some("200") {
      return Err(Error::Status {
         path:   path.to_owned(),
         status: status.to_owned(),
      });
   }
   Ok(body.to_owned())
}

pub fn probe(shell: &str, token: &str) -> Result<Report, Error> {
   let mut report = Report::default();
   let shape = |path: &str| {
      Error::Shape {
         path: path.to_owned(),
      }
   };

   let health = ask(shell, token, "GET", "/health", &[])?;
   let health = serde_json::from_str::<Health>(&health).map_err(|_| shape("/health"))?;
   report
      .notes
      .push(format!("{} hooks recorded", health.patches.len()));
   for patch in health.patches {
      if let Some(error) = patch.error {
         report
            .failures
            .push(format!("hook {} did not land: {error}", patch.name));
      }
   }

   let plugins = ask(shell, token, "GET", "/plugins", &[])?;
   let plugins = serde_json::from_str::<Vec<Plugin>>(&plugins).map_err(|_| shape("/plugins"))?;
   for plugin in plugins.iter().filter(|plugin| plugin.enabled) {
      if let Some(error) = &plugin.error {
         report
            .failures
            .push(format!("plugin {} did not start: {error}", plugin.name));
      }
   }

   let command = |request: &str| ask(shell, token, "POST", "/commands", request.as_bytes());
   let guilds = command(r#"{"type":"list_guilds"}"#)?;
   let muted = if let Some(guild) = discord::first_guild(&guilds) {
      Some(command(&format!(
         r#"{{"type":"guild_mute_settings","guild_id":"{guild}"}}"#
      ))?)
   } else {
      report
         .failures
         .push("the account is in no server, so the client is signed out".to_owned());
      None
   };
   let unread = command(r#"{"type":"list_unread_channels"}"#)?;
   let answers = [
      (Reply::ListGuilds, "list_guilds", Some(guilds)),
      (
         Reply::ListUnreadChannels,
         "list_unread_channels",
         Some(unread),
      ),
      (Reply::GuildMuteSettings, "guild_mute_settings", muted),
      (
         Reply::GetSettings,
         "get_settings",
         Some(command(r#"{"type":"get_settings"}"#)?),
      ),
      (
         Reply::GetLocale,
         "get_locale",
         Some(command(r#"{"type":"get_locale"}"#)?),
      ),
      (
         Reply::ListRelationships,
         "list_relationships",
         Some(command(
            r#"{"type":"list_relationships","filter":"online"}"#,
         )?),
      ),
   ];

   for (reply, name, answer) in answers {
      let Some(answer) = answer else { continue };
      match reply.check(&answer) {
         Ok(extra) if extra.len() > CROWD => {
            report
               .notes
               .push(format!("{name} also sends {} other fields", extra.len()));
         },
         Ok(extra) => {
            for field in extra {
               report.notes.push(format!("{name} also sends {field}"));
            }
         },
         Err(drift) => {
            report
               .failures
               .push(format!("{name} no longer fits: {drift}"));
         },
      }
   }
   Ok(report)
}

pub const SETTLE: Duration = Duration::from_secs(4);

#[derive(Serialize)]
struct Press {
   slot: MountSlot,
}

#[derive(Serialize)]
pub struct Set<'a> {
   pub key:   &'a str,
   pub value: Chosen,
}

const DRAW: Duration = Duration::from_secs(6);

pub fn canary(shell: &str, token: &str, wasm: &[u8]) -> Result<Report, Error> {
   ask(shell, token, "PUT", "/plugins/canary", wasm)?;
   ask(shell, token, "POST", "/plugins/canary/enable", &[])?;
   thread::sleep(DRAW);
   let log = ask(shell, token, "GET", "/logs", &[]);
   ask(shell, token, "DELETE", "/plugins/canary", &[])?;
   let log = log?;

   let mut report = Report::default();
   let mut said = log
      .lines()
      .filter_map(|line| line.split_once("canary: ").map(|(_, said)| said))
      .collect::<Vec<&str>>();
   said.sort_unstable();
   said.dedup();

   for line in &said {
      match line.split_once(' ') {
         Some(("refused", place)) if place.ends_with("not-on-this-platform") => {
            report.notes.push(format!("this platform has no {place}"));
         },
         Some(("refused", place)) => report.failures.push(format!("refused {place}")),
         _ => report.notes.push((*line).to_owned()),
      }
   }
   if !said.iter().any(|line| line.starts_with("got ")) {
      report
         .failures
         .push("the canary logged nothing, so it did not start".to_owned());
   } else if !said.iter().any(|line| line.starts_with("drew ")) {
      report.failures.push(
         "Discord drew none of the canary's decorations: open a channel with messages first"
            .to_owned(),
      );
   }
   Ok(report)
}

const MADE: u32 = 22;

pub fn buttons(shell: &str, token: &str) -> Result<Report, Error> {
   let shape = |path: &str| {
      Error::Shape {
         path: path.to_owned(),
      }
   };
   let guilds = ask(
      shell,
      token,
      "POST",
      "/commands",
      br#"{"type":"list_guilds"}"#,
   )?;
   let guilds = discord::guild_ids(&guilds).ok_or_else(|| shape("/commands"))?;
   if let Some(server) = guilds
      .into_iter()
      .find(|id| id.parse::<u64>().map_or(true, |id| id >> MADE != 0))
   {
      return Err(Error::Real { server });
   }

   let plugins = ask(shell, token, "GET", "/plugins", &[])?;
   let plugins = serde_json::from_str::<Vec<Plugin>>(&plugins).map_err(|_| shape("/plugins"))?;
   let mut report = Report::default();
   let mut pressed = 0_usize;
   for plugin in plugins.iter().filter(|plugin| plugin.enabled) {
      let path = format!("/plugins/{}/buttons", plugin.name);
      let slots = ask(shell, token, "GET", &path, &[])?;
      let slots = serde_json::from_str::<Vec<MountSlot>>(&slots).map_err(|_| shape(&path))?;
      for slot in slots {
         let press = serde_json::to_vec(&Press { slot }).map_err(|_| shape(&path))?;
         if let Err(error) = ask(shell, token, "POST", &path, &press) {
            report
               .failures
               .push(format!("{} did not take a press: {error}", plugin.name));
         }
         pressed += 1;
      }
   }
   report.notes.push(format!("{pressed} buttons pressed"));
   thread::sleep(SETTLE);

   let after = probe(shell, token)?;
   report.failures.extend(after.failures);
   Ok(report)
}
