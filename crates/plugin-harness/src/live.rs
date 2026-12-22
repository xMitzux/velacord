use std::{
   fs,
   path::Path,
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

use phoenix_runtime::{
   Chosen,
   store,
};
use serde::Deserialize;

use crate::{
   discord,
   probe::{
      self,
      Error,
      Plugin,
      Report,
      Set,
      ask,
   },
   recorder::ACCOUNT,
   server::{
      Told,
      Where,
   },
};

const START: Duration = Duration::from_secs(180);
const TAKEN: Duration = Duration::from_secs(20);
const DRAWN: Duration = Duration::from_secs(10);

const SAID: [&str; 6] = [
   "",
   "pushed by the harness",
   "**bold** ||spoiler|| `code` <@1> @everyone <#1> <:name:1>",
   "https://example.com/a.gif\nhttps://example.com/b.png",
   "\u{202e}\u{1f600} \u{627}\u{644}\u{639}\u{631}\u{628}\u{64a}\u{629}",
   LONGEST,
];
const LONGEST: &str = match str::from_utf8(&[b'x'; 4000]) {
   Ok(longest) => longest,
   Err(_) => "",
};

const PIECES: [&str; 20] = [
   "hello",
   "**",
   "||",
   "`",
   "```rs\nfn main() {}\n```",
   "> ",
   "# ",
   "<@1>",
   "<@&1>",
   "<#1>",
   "@everyone",
   "<:name:1>",
   "<a:name:1>",
   "<t:0:R>",
   "https://example.com/post?utm_source=mail&id=3",
   "[text](https://example.com)",
   "\u{1f600}",
   "\u{202e}",
   "\u{200b}",
   "\u{627}\u{644}\u{639}\u{631}\u{628}\u{64a}\u{629}",
];
const JOINS: [&str; 3] = ["", " ", "\n"];
const RANDOM: usize = 24;

struct Random(u64);

impl Random {
   fn below(&mut self, limit: usize) -> usize {
      self.0 ^= self.0 << 13;
      self.0 ^= self.0 >> 7;
      self.0 ^= self.0 << 17;
      usize::try_from(self.0 % limit as u64).unwrap_or_default()
   }

   fn message(&mut self) -> String {
      let mut message = String::new();
      for _ in 0..=self.below(8) {
         message.push_str(PIECES[self.below(PIECES.len())]);
         message.push_str(JOINS[self.below(JOINS.len())]);
      }
      message
   }
}

enum Push<'push> {
   Say(&'push str),
   Edit(&'push str),
   Delete,
}

impl Push<'_> {
   const fn route(&self) -> &'static str {
      match self {
         Self::Say(_) => "/harness/say",
         Self::Edit(_) => "/harness/edit",
         Self::Delete => "/harness/delete",
      }
   }

   const fn event(&self) -> &'static str {
      match self {
         Self::Say(_) => "MESSAGE_CREATE",
         Self::Edit(_) => "MESSAGE_UPDATE",
         Self::Delete => "MESSAGE_DELETE",
      }
   }

   const fn content(&self) -> &str {
      match self {
         Self::Say(content) | Self::Edit(content) => content,
         Self::Delete => "",
      }
   }
}

pub struct Live<'live> {
   pub shell:  &'live str,
   pub data:   &'live Path,
   pub fake:   &'live str,
   pub client: &'live str,
   pub canary: &'live [u8],
   pub seed:   u64,
}

fn wait<T>(
   what: &'static str,
   limit: Duration,
   mut step: impl FnMut() -> Option<T>,
) -> Result<T, Error> {
   let start = Instant::now();
   loop {
      if let Some(found) = step() {
         return Ok(found);
      }
      if start.elapsed() > limit {
         return Err(Error::Never {
            what,
            seconds: limit.as_secs(),
         });
      }
      thread::sleep(Duration::from_millis(250));
   }
}

impl Live<'_> {
   fn content(&self, id: u64) -> Option<String> {
      #[derive(Deserialize)]
      struct Kept {
         content: String,
      }

      let cache = self
         .data
         .join("store")
         .join(ACCOUNT.to_string())
         .join("cache.sqlite");
      let rows = store::sqlite(&cache, "SELECT v FROM messages WHERE k LIKE ?", &[format!(
         "%:{id:020}"
      )])
      .ok()?;
      serde_json::from_str::<Kept>(rows.first("v")?.text()?)
         .ok()
         .map(|kept| kept.content)
   }

   fn taken(&self, token: &str, push: &Push<'_>) -> Result<(), Error> {
      ask(self.shell, token, "POST", "/clear", &[])?;
      self.push(push)?;
      let events = format!("/events?match={}", push.event());
      wait(push.event(), TAKEN, || {
         ask(self.shell, token, "GET", &events, &[])
            .ok()
            .filter(|seen| seen.contains(push.event()))
      })
      .map(drop)
   }

   fn clear_urls(&self, report: &mut Report) -> Result<(), Error> {
      let id = self.push(&Push::Say("https://example.com/post?utm_source=mail&id=3"))?;
      let kept = wait("Discord storing a message", TAKEN, || self.content(id))?;
      if kept != "https://example.com/post?id=3" {
         report
            .failures
            .push("clear-urls left the tracker on a link Discord stored".to_owned());
      }
      Ok(())
   }

   fn push(&self, push: &Push<'_>) -> Result<u64, Error> {
      let told = ask(
         self.fake,
         "",
         "POST",
         push.route(),
         push.content().as_bytes(),
      )?;
      serde_json::from_str::<Told>(&told)
         .map(|told| told.id)
         .map_err(|_| {
            Error::Shape {
               path: push.route().to_owned(),
            }
         })
   }

   fn block_keywords(&self, token: &str, report: &mut Report) -> Result<(), Error> {
      const SETTING: &str = "/plugins/block-keywords/setting";
      let set = serde_json::to_vec(&Set {
         key:   "blockedWords",
         value: Chosen::Text("spoiler".to_owned()),
      })
      .map_err(|_| {
         Error::Shape {
            path: SETTING.to_owned(),
         }
      })?;
      ask(self.shell, token, "POST", SETTING, &set)?;

      let blocked = self.push(&Push::Say("a huge SPOILER"))?;
      let kept = self.push(&Push::Say("nothing to see"))?;
      wait("Discord storing a message", TAKEN, || {
         self.content(kept).map(drop)
      })?;
      if self.content(blocked).is_some() {
         report
            .failures
            .push("block-keywords let a message with a blocked word into Discord".to_owned());
      }
      Ok(())
   }

   pub fn run(&self) -> Result<Report, Error> {
      let shell = self.shell;
      let shape = |path: &str| {
         Error::Shape {
            path: path.to_owned(),
         }
      };
      let homes = [Some(self.data.join("velacord")), std::env::var_os("PHOENIX_HOME").map(Into::into)]
         .into_iter()
         .flatten()
         .chain(
            std::env::var_os("LOCALAPPDATA").map(|local| std::path::Path::new(&local).join("VelacordData")),
         )
         .collect::<Vec<std::path::PathBuf>>();
      let (home, token) = wait("the debug shell's token", START, || {
         homes.iter().find_map(|home| {
            fs::read_to_string(home.join("debug-shell-token"))
               .ok()
               .filter(|token| !token.trim().is_empty())
               .map(|token| (home.clone(), token))
         })
      })?;
      let token = token.trim();
      wait("the account signing in", START, || {
         let guilds = ask(
            shell,
            token,
            "POST",
            "/commands",
            br#"{"type":"list_guilds"}"#,
         )
         .ok()?;
         discord::first_guild(&guilds)
      })?;
      thread::sleep(probe::SETTLE);

      let mut report = Report::default();
      let listed = ask(shell, token, "GET", "/plugins", &[])?;
      let listed = serde_json::from_str::<Vec<Plugin>>(&listed).map_err(|_| shape("/plugins"))?;
      let built = fs::read_dir(home.join("plugins"))
         .into_iter()
         .flatten()
         .filter_map(Result::ok)
         .filter(|entry| entry.path().extension().is_some_and(|kind| kind == "wasm"))
         .count();
      let started = listed
         .iter()
         .filter(|plugin| plugin.enabled && plugin.error.is_none())
         .count();
      report
         .notes
         .push(format!("{started} of {} plugins started", listed.len()));
      if listed.len() < built {
         report.failures.push(format!(
            "the client lists {} plugins of the {built} in its folder",
            listed.len()
         ));
      }
      report.take(probe::probe(shell, token)?);

      let spot = ask(self.fake, "", "GET", "/harness/channel", &[])?;
      let spot = serde_json::from_str::<Where>(&spot).map_err(|_| shape("/harness/channel"))?;
      let link = format!("discord://-/channels/{}/{}", spot.server, spot.channel);
      let mut second = Command::new(self.client)
         .arg(&link)
         .stdout(Stdio::null())
         .stderr(Stdio::null())
         .spawn()
         .map_err(|source| {
            Error::Io {
               path: self.client.to_owned(),
               source,
            }
         })?;
      thread::spawn(move || second.wait());
      thread::sleep(DRAWN);
      report.take(probe::canary(shell, token, self.canary)?);
      report.take(probe::buttons(shell, token)?);

      let pushes = SAID
         .iter()
         .map(|said| Push::Say(said))
         .chain([Push::Edit("edited by the harness"), Push::Delete]);
      for push in pushes {
         self.taken(token, &push)?;
      }
      let mut random = Random(self.seed.max(1));
      for _ in 0..RANDOM {
         self.taken(token, &Push::Say(&random.message()))?;
      }
      report.notes.push(format!("{RANDOM} random messages taken"));

      self.clear_urls(&mut report)?;
      self.block_keywords(token, &mut report)?;

      report.take(probe::probe(shell, token)?);
      Ok(report)
   }
}
