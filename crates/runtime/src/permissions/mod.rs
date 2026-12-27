mod links;
#[cfg(test)] mod tests;

use std::{
   collections::BTreeSet,
   fmt,
};

pub use links::{
   Links,
   UrlHost,
   badge_target,
   url_host,
   url_hosts,
   web_url,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Permission {
   Gateway,
   Rewrite,
   GatewaySend,
   DiscordRead,
   DiscordWrite,
   Http,
   Messages,
   Hooks,
   Native,
   Audio,
   Navigation,
   Presence,
   Voice,
   Recording,
   Sharing,
}

type Words = [&'static str; 3];

const EVERY: [(Permission, Words); 15] = [
   (Permission::Gateway, [
      "gateway",
      "Gateway events",
      "every event and the message cache",
   ]),
   (Permission::Rewrite, [
      "rewrite",
      "Event rewrites",
      "change or drop events",
   ]),
   (Permission::GatewaySend, [
      "gateway-send",
      "Gateway sends",
      "change or drop what Discord sends, like presence and voice",
   ]),
   (Permission::DiscordRead, [
      "discord-read",
      "Discord API reads",
      "read anything as you",
   ]),
   (Permission::DiscordWrite, [
      "discord-write",
      "Discord API writes",
      "change anything as you",
   ]),
   (Permission::Http, ["http", "Web requests", "any host"]),
   (Permission::Messages, [
      "messages",
      "Messages",
      "read and rewrite",
   ]),
   (Permission::Hooks, ["hooks", "Hooks", "full access"]),
   (Permission::Native, [
      "native",
      "Native code",
      "runs its own code, unchecked",
   ]),
   (Permission::Audio, [
      "audio",
      "Sound and speech",
      "plays sounds and reads text aloud",
   ]),
   (Permission::Navigation, [
      "navigation",
      "Navigation",
      "opens channels and messages",
   ]),
   (Permission::Presence, [
      "presence",
      "Rich presence",
      "shows an activity on your profile",
   ]),
   (Permission::Voice, [
      "voice",
      "Voice channels",
      "joins voice channels as you",
   ]),
   (Permission::Recording, [
      "recording",
      "Sound recording",
      "records Discord's sound and your microphone",
   ]),
   (Permission::Sharing, [
      "sharing",
      "Screen sharing",
      "starts and stops streams of your screen",
   ]),
];

impl Permission {
   const fn words(self) -> Words {
      EVERY[self as usize].1
   }

   #[must_use]
   pub const fn label(self) -> &'static str {
      self.words()[1]
   }

   #[must_use]
   pub const fn summary(self) -> &'static str {
      self.words()[2]
   }
}

impl fmt::Display for Permission {
   fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
      f.write_str(self.words()[0])
   }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Permissions(pub BTreeSet<Permission>);

const DISCORDS: [&str; 4] = [
   "discord.com",
   "discord.gg",
   "discordapp.com",
   "discordapp.net",
];

fn is_discords(host: &str) -> bool {
   let belongs = |domain: &str| {
      let before = host.strip_suffix(domain);
      before.is_some_and(|before| before.is_empty() || before.ends_with('.'))
   };
   DISCORDS.into_iter().any(belongs)
}

impl Permissions {
   #[must_use]
   pub fn declared(&self) -> Vec<Permission> {
      Vec::from_iter(self.0.iter().copied())
   }

   #[must_use]
   pub fn allows(&self, wanted: Permission) -> bool {
      let by_hooks = wanted != Permission::Native && self.0.contains(&Permission::Hooks);
      by_hooks || self.0.contains(&wanted)
   }

   #[must_use]
   pub fn widened(&self, newer: &Self) -> Vec<Permission> {
      let mut added = newer.declared();
      added.retain(|&permission| !self.allows(permission));
      added
   }

   #[must_use]
   pub fn points_anywhere(&self) -> bool {
      self.allows(Permission::Http)
   }

   #[must_use]
   pub fn host(&self, host: &str) -> bool {
      self.points_anywhere() || is_discords(host)
   }

   fn reaches(&self, host: &UrlHost) -> bool {
      match host {
         UrlHost::Named(name) => self.host(name),
         UrlHost::Unreadable => self.points_anywhere(),
      }
   }

   #[must_use]
   pub fn fetch(&self, url: &str) -> bool {
      self.points_anywhere() && url_hosts(url).is_some()
   }

   #[must_use]
   pub fn link(&self, url: &str) -> bool {
      let reaches = |hosts: BTreeSet<UrlHost>| hosts.iter().all(|host| self.reaches(host));
      url.starts_with("discord://") || url_hosts(url).is_some_and(reaches)
   }

   #[must_use]
   pub fn image(&self, uri: &str) -> bool {
      let uri = uri.trim_start_matches(|ch: char| ch <= ' ' || ch.is_whitespace());
      let uri = uri.replace(['\t', '\n', '\r'], "");
      let begins = |start: &str| {
         let begin = uri.as_bytes().get(..start.len());
         begin.is_some_and(|begin| begin.eq_ignore_ascii_case(start.as_bytes()))
      };
      if !["https:", "http:", "//"].into_iter().any(begins) {
         return true;
      }
      let links = Links::in_text(&uri);
      let mut hosts = links.hosts().peekable();
      hosts.peek().is_some() && hosts.all(|host| self.reaches(host))
   }

   #[must_use]
   pub fn foreign(&self, links: &Links, known: impl Fn(&str) -> bool) -> Option<UrlHost> {
      let unknown = links.each().filter(|(url, _)| !known(url));
      let mut hosts = unknown.flat_map(|(_, hosts)| hosts);
      hosts.find(|host| !self.reaches(host)).cloned()
   }

   #[must_use]
   pub fn added(
      &self,
      before: &Links,
      after: &Links,
      seen: impl Fn(&str) -> bool,
   ) -> Option<UrlHost> {
      self.foreign(after, |url| before.vouch_for(url) || seen(url))
   }
}
