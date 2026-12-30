use std::{
   env,
   fs,
   path::{
      Path,
      PathBuf,
   },
   process::{
      Command,
      Stdio,
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use misstep::{
   Result,
   ResultExt as _,
   bail,
};
use phoenix_runtime::store;
use serde::Deserialize;
use serde_json::{
   Value,
   json,
};

use crate::{
   checks::{
      self,
      Report,
   },
   commands,
   shell::Shell,
   world::ME,
};

const SIGNS_IN: Duration = Duration::from_secs(180);
const ARRIVES: Duration = Duration::from_secs(20);
const OPENS: Duration = Duration::from_secs(10);
const SETTLES: Duration = Duration::from_secs(4);
const LOOKS_AGAIN: Duration = Duration::from_millis(250);

const LONGEST: usize = 4000;
const MIXED: usize = 24;

const FIXED: [&str; 5] = [
   "",
   "sent out by the harness",
   "**bold** ||spoiler|| `code` <@1> @everyone <#1> <:name:1>",
   "https://example.com/a.gif\nhttps://example.com/b.png",
   "\u{202E}\u{1F600} \u{627}\u{644}\u{639}\u{631}\u{628}\u{64A}\u{629}",
];

const PARTS: [&str; 20] = [
   "hi",
   "**",
   "||",
   "`",
   "~~",
   "\n> ",
   "\n# ",
   "\n- ",
   "```js\nlet a = 1;\n```",
   "<@1>",
   "<@&1>",
   "<#1>",
   "@here",
   "<a:wave:1> <:wave:1>",
   "<t:1766700000:R>",
   "[site](https://example.com)",
   "https://example.com/a?utm_source=x&b=2",
   "\u{1F469}\u{200D}\u{1F680}",
   "\u{202E}\u{200B}",
   "\u{645}\u{631}\u{62D}\u{628}\u{627}",
];

pub struct Live<'a> {
   pub address: &'a str,
   pub data:    &'a Path,
   pub server:  &'a str,
   pub program: &'a str,
   pub canary:  &'a [u8],
   pub seed:    u64,
}

fn wait_for<T>(what: &str, limit: Duration, mut look: impl FnMut() -> Option<T>) -> Result<T> {
   let started = Instant::now();
   loop {
      if let Some(found) = look() {
         return Ok(found);
      }
      if started.elapsed() > limit {
         bail!("{what} takes longer than {} seconds", limit.as_secs());
      }
      thread::sleep(LOOKS_AGAIN);
   }
}

fn mixed(seed: u64) -> String {
   let mut state = seed;
   let mut next = move |limit: usize| {
      state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
      let mut mixed = (state ^ (state >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
      mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
      usize::try_from((mixed ^ (mixed >> 31)) % limit as u64).unwrap_or_default()
   };
   let parts = (0..=next(8)).map(|_| [PARTS[next(PARTS.len())], ["", " ", "\n"][next(3)]].concat());
   parts.collect()
}

impl Live<'_> {
   pub fn run(&self) -> Result<Report> {
      let (home, token) = wait_for("the token for the debug shell", SIGNS_IN, || self.token())?;
      let shell = Shell {
         address: self.address,
         token:   &token,
      };
      wait_for("an account that signs in", SIGNS_IN, || {
         let guilds = shell.command(&json!({ "type": "list_guilds" })).ok()?;
         commands::guild_ids(&guilds)?.into_iter().next()
      })?;
      thread::sleep(SETTLES);

      let mut report = started(shell, &home.join("plugins"))?;
      report.join(checks::health(shell)?);

      self.open_the_channel()?;
      report.join(checks::canary(shell, self.canary)?);
      report.join(checks::buttons(shell)?);

      let longest = "x".repeat(LONGEST);
      for text in FIXED.into_iter().chain([longest.as_str()]) {
         self.arrives(shell, "say", text)?;
      }
      self.arrives(shell, "edit", "the harness changed this")?;
      self.arrives(shell, "delete", "")?;
      for at in 0..MIXED as u64 {
         self.arrives(shell, "say", &mixed(self.seed.wrapping_add(at)))?;
      }
      report.note(format!("{MIXED} mixed messages went in"));

      self.clear_urls(&mut report)?;
      self.block_keywords(shell, &mut report)?;
      report.join(checks::health(shell)?);
      Ok(report)
   }

   fn token(&self) -> Option<(PathBuf, String)> {
      let named = env::var_os("PHOENIX_HOME").map(PathBuf::from);
      let usual = env::var_os("LOCALAPPDATA").map(|local| Path::new(&local).join("VelacordData"));
      [Some(self.data.join("velacord")), named, usual]
         .into_iter()
         .flatten()
         .find_map(|home| {
            let token = fs::read_to_string(home.join("debug-shell-token")).ok()?;
            let token = token.trim().to_owned();
            (!token.is_empty()).then_some((home, token))
         })
   }

   const fn fake(&self) -> Shell<'_> {
      Shell {
         address: self.server,
         token:   "",
      }
   }

   fn open_the_channel(&self) -> Result<()> {
      #[derive(Deserialize)]
      struct Spot {
         server:  u64,
         channel: u64,
      }

      let Spot { server, channel } = self.fake().get("/harness/channel")?;
      let mut opener = Command::new(self.program)
         .arg(format!("discord://-/channels/{server}/{channel}"))
         .stdout(Stdio::null())
         .stderr(Stdio::null())
         .spawn()
         .with_context(|| self.program.to_owned())?;
      thread::spawn(move || opener.wait());
      thread::sleep(OPENS);
      Ok(())
   }

   fn push(&self, change: &str, text: &str) -> Result<u64> {
      let path = format!("/harness/{change}");
      let told = self.fake().ask("POST", &path, text.as_bytes())?;
      let told = serde_json::from_str::<Value>(&told)?;
      told["id"]
         .as_u64()
         .map_or_else(|| bail!("{path}: that names no message"), Ok)
   }

   fn arrives(&self, shell: Shell<'_>, change: &str, text: &str) -> Result<()> {
      let event = match change {
         "say" => "MESSAGE_CREATE",
         "edit" => "MESSAGE_UPDATE",
         _ => "MESSAGE_DELETE",
      };
      shell.ask("POST", "/clear", &[])?;
      self.push(change, text)?;
      let seen = format!("/events?match={event}");
      wait_for(event, ARRIVES, || {
         let events = shell.ask("GET", &seen, &[]).ok()?;
         events.contains(event).then_some(())
      })
   }

   fn stored(&self, message: u64) -> Option<String> {
      let account = self.data.join("store").join(ME.to_string());
      let find = "SELECT v FROM messages WHERE k LIKE ?";
      let rows = store::sqlite(&account.join("cache.sqlite"), find, &[format!(
         "%:{message:020}"
      )])
      .ok()?;
      let message = serde_json::from_str::<Value>(rows.first("v")?.text()?).ok()?;
      message["content"].as_str().map(str::to_owned)
   }

   fn stored_soon(&self, message: u64) -> Result<String> {
      wait_for("a message Discord keeps", ARRIVES, || self.stored(message))
   }

   fn clear_urls(&self, report: &mut Report) -> Result<()> {
      let link = self.push("say", "https://example.com/post?utm_source=mail&id=3")?;
      if self.stored_soon(link)? != "https://example.com/post?id=3" {
         report.fail("Discord keeps a link clear-urls should have cleaned");
      }
      Ok(())
   }

   fn block_keywords(&self, shell: Shell<'_>, report: &mut Report) -> Result<()> {
      let words = json!({ "key": "blockedWords", "value": "spoiler" });
      shell.post("/plugins/block-keywords/setting", &words)?;
      let blocked = self.push("say", "a huge SPOILER")?;
      let fine = self.push("say", "nothing to see")?;
      self.stored_soon(fine)?;
      if self.stored(blocked).is_some() {
         report.fail("Discord got a message block-keywords should have stopped");
      }
      Ok(())
   }
}

fn started(shell: Shell<'_>, folder: &Path) -> Result<Report> {
   let plugins = shell.plugins()?;
   let running = plugins
      .iter()
      .filter(|plugin| plugin.enabled && plugin.error.is_none());
   let is_plugin = |path: &Path| path.extension().is_some_and(|kind| kind == "wasm");
   let files = fs::read_dir(folder).into_iter().flatten().flatten();
   let files = files.filter(|file| is_plugin(&file.path())).count();

   let mut report = Report::default();
   report.note(format!(
      "{} of {} plugins started",
      running.count(),
      plugins.len()
   ));
   if plugins.len() < files {
      report.fail(format!(
         "{} plugins are listed, the folder has {files}",
         plugins.len()
      ));
   }
   Ok(report)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_seed_always_gives_the_same_message() {
      assert_eq!(mixed(7), mixed(7));
      let messages = (0..MIXED as u64).map(mixed).collect::<Vec<String>>();
      assert!(
         messages
            .iter()
            .all(|message| !message.is_empty() && message.len() < LONGEST)
      );
      assert!(messages.iter().any(|message| *message != messages[0]));
   }
}
