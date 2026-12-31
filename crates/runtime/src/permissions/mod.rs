mod links;
#[cfg(test)] mod tests;

use std::{
   collections::BTreeSet,
   fmt,
};

pub use links::{
   LinkHost,
   Links,
   host_in_url,
   hosts_in_urls,
   is_web_address,
   where_badge_leads,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Permission {
   Gateway,
   Rewrite,
   Outgoing,
   DiscordRead,
   DiscordWrite,
   Http,
   Messages,
   Hooks,
   Audio,
   Navigation,
   Presence,
   Voice,
   Recording,
   Sharing,
}

type Words = [&'static str; 3];

const EVERY: [(Permission, Words); 14] = [
   (Permission::Gateway, [
      "gateway",
      "Gateway events",
      "sees all that Discord receives, and the messages it keeps",
   ]),
   (Permission::Rewrite, [
      "rewrite",
      "Event rewrites",
      "changes events or holds them back",
   ]),
   (Permission::Outgoing, [
      "gateway-send",
      "Gateway sends",
      "changes what Discord sends or holds it back, your status and calls too",
   ]),
   (Permission::DiscordRead, [
      "discord-read",
      "Reading from Discord's API",
      "sees all your account can see",
   ]),
   (Permission::DiscordWrite, [
      "discord-write",
      "Writing to Discord's API",
      "does all your account can do",
   ]),
   (Permission::Http, ["http", "Web requests", "any host"]),
   (Permission::Messages, [
      "messages",
      "Messages",
      "sees and changes them",
   ]),
   (Permission::Hooks, ["hooks", "Hooks", "full access"]),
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

fn belongs_to_discord(host: &str) -> bool {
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
      self.0.contains(&Permission::Hooks) || self.0.contains(&wanted)
   }

   #[must_use]
   pub fn widened(&self, newer: &Self) -> Vec<Permission> {
      let mut added = newer.declared();
      added.retain(|&permission| !self.allows(permission));
      added
   }

   #[must_use]
   pub fn reaches_everything(&self) -> bool {
      self.allows(Permission::Http)
   }

   #[must_use]
   pub fn host(&self, host: &str) -> bool {
      self.reaches_everything() || belongs_to_discord(host)
   }

   fn reaches(&self, host: &LinkHost) -> bool {
      match host {
         LinkHost::Named(name) => self.host(name),
         LinkHost::Unreadable => self.reaches_everything(),
      }
   }

   #[must_use]
   pub fn fetch(&self, url: &str) -> bool {
      self.reaches_everything() && hosts_in_urls(url).is_some()
   }

   #[must_use]
   pub fn link(&self, url: &str) -> bool {
      let reaches = |hosts: BTreeSet<LinkHost>| hosts.iter().all(|host| self.reaches(host));
      url.starts_with("discord://") || hosts_in_urls(url).is_some_and(reaches)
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
   pub fn foreign(&self, links: &Links, known: impl Fn(&str) -> bool) -> Option<LinkHost> {
      let refused = links.each().find_map(|(url, hosts)| {
         let host = hosts.iter().find(|host| !self.reaches(host))?;
         (!known(url)).then_some(host)
      });
      refused.cloned()
   }

   pub fn out_of_reach<'links>(&self, links: &'links Links) -> impl Iterator<Item = &'links str> {
      let is_foreign = |hosts: &BTreeSet<LinkHost>| !hosts.iter().all(|host| self.reaches(host));
      links
         .each()
         .filter(move |(_, hosts)| is_foreign(hosts))
         .map(|(url, _)| url)
   }

   #[must_use]
   pub fn added(
      &self,
      before: &Links,
      after: &Links,
      seen: impl Fn(&str) -> bool,
   ) -> Option<LinkHost> {
      self.foreign(after, |url| before.vouch_for(url) || seen(url))
   }
}
