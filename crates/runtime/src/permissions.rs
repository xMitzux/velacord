use std::{
   collections::{
      BTreeMap,
      BTreeSet,
   },
   fmt,
   str::FromStr,
};

use serde::{
   Deserializer,
   de::{
      DeserializeSeed,
      MapAccess,
      SeqAccess,
      Visitor,
   },
};

use crate::banner;

#[derive(Debug, flub::Error)]
pub enum PermissionError {
   #[error(
      "@permissions: {0} is not one of gateway, rewrite, gateway-send, discord, discord-read, \
       discord-write, http, messages, hooks, native, audio, navigation, presence, voice, recording, sharing"
   )]
   Unknown(String),
}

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

impl Permission {
   #[must_use]
   pub const fn label(self) -> &'static str {
      match self {
         Self::Gateway => "Gateway events",
         Self::Rewrite => "Event rewrites",
         Self::GatewaySend => "Gateway sends",
         Self::DiscordRead => "Discord API reads",
         Self::DiscordWrite => "Discord API writes",
         Self::Http => "Web requests",
         Self::Messages => "Messages",
         Self::Hooks => "Hooks",
         Self::Native => "Native code",
         Self::Audio => "Sound and speech",
         Self::Navigation => "Navigation",
         Self::Presence => "Rich presence",
         Self::Voice => "Voice channels",
         Self::Recording => "Sound recording",
         Self::Sharing => "Screen sharing",
      }
   }

   #[must_use]
   pub const fn summary(self) -> &'static str {
      match self {
         Self::Gateway => "every event and the message cache",
         Self::Rewrite => "change or drop events",
         Self::GatewaySend => "change or drop what Discord sends, like presence and voice",
         Self::DiscordRead => "read anything as you",
         Self::DiscordWrite => "change anything as you",
         Self::Http => "any host",
         Self::Messages => "read and rewrite",
         Self::Hooks => "full access",
         Self::Native => "runs its own code, unchecked",
         Self::Audio => "plays sounds and reads text aloud",
         Self::Navigation => "opens channels and messages",
         Self::Presence => "shows an activity on your profile",
         Self::Voice => "joins voice channels as you",
         Self::Recording => "records Discord's sound and your microphone",
         Self::Sharing => "starts and stops streams of your screen",
      }
   }
}

impl fmt::Display for Permission {
   fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
      formatter.write_str(match self {
         Self::Gateway => "gateway",
         Self::Rewrite => "rewrite",
         Self::GatewaySend => "gateway-send",
         Self::DiscordRead => "discord-read",
         Self::DiscordWrite => "discord-write",
         Self::Http => "http",
         Self::Messages => "messages",
         Self::Hooks => "hooks",
         Self::Native => "native",
         Self::Audio => "audio",
         Self::Navigation => "navigation",
         Self::Presence => "presence",
         Self::Voice => "voice",
         Self::Recording => "recording",
         Self::Sharing => "sharing",
      })
   }
}

impl FromStr for Permission {
   type Err = PermissionError;

   fn from_str(name: &str) -> Result<Self, Self::Err> {
      match name {
         "gateway" => Ok(Self::Gateway),
         "rewrite" => Ok(Self::Rewrite),
         "gateway-send" => Ok(Self::GatewaySend),
         "discord-read" => Ok(Self::DiscordRead),
         "discord-write" => Ok(Self::DiscordWrite),
         "http" => Ok(Self::Http),
         "messages" => Ok(Self::Messages),
         "hooks" => Ok(Self::Hooks),
         "native" => Ok(Self::Native),
         "audio" => Ok(Self::Audio),
         "navigation" => Ok(Self::Navigation),
         "presence" => Ok(Self::Presence),
         "voice" => Ok(Self::Voice),
         "recording" => Ok(Self::Recording),
         "sharing" => Ok(Self::Sharing),
         _ => Err(PermissionError::Unknown(name.to_owned())),
      }
   }
}

pub enum Permissions {
   Console,
   Declared(BTreeSet<Permission>),
}

impl FromStr for Permissions {
   type Err = PermissionError;

   fn from_str(source: &str) -> Result<Self, Self::Err> {
      let mut declared = BTreeSet::new();
      for (key, value) in banner(source) {
         if key == "permissions" {
            for name in value.split_whitespace() {
               match name {
                  "gateway" => declared.extend([Permission::Gateway, Permission::Rewrite]),
                  "discord" => declared.extend([Permission::DiscordRead, Permission::DiscordWrite]),
                  _ => {
                     declared.insert(name.parse()?);
                  },
               }
            }
         }
      }
      Ok(Self::Declared(declared))
   }
}

fn discord_host(host: &str) -> bool {
   [
      "discord.com",
      "discordapp.com",
      "discord.gg",
      "discordapp.net",
   ]
   .iter()
   .any(|domain| {
      host == *domain
         || host
            .strip_suffix(domain)
            .is_some_and(|sub| sub.ends_with('.'))
   })
}

const BADGE: &str = "phx_u_";

#[must_use]
pub fn badge_target(hex: &str) -> Option<String> {
   if hex.is_empty() || !hex.len().is_multiple_of(2) {
      return None;
   }
   let bytes = hex
      .as_bytes()
      .as_chunks::<2>()
      .0
      .iter()
      .map(|&[high, low]| {
         let high = char::from(high).to_digit(16)?;
         let low = char::from(low).to_digit(16)?;
         u8::try_from((high << 4) | low).ok()
      })
      .collect::<Option<Vec<u8>>>()?;
   String::from_utf8(bytes)
      .ok()
      .filter(|url| url.starts_with("https://"))
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum UrlHost {
   Named(String),
   Unreadable,
}

impl fmt::Display for UrlHost {
   fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
      match self {
         Self::Named(name) => formatter.write_str(name),
         Self::Unreadable => formatter.write_str("a host with escaped or bracketed bytes"),
      }
   }
}

fn readings(rest: &str) -> BTreeSet<UrlHost> {
   let rest = rest.trim_start_matches(['/', '\\', '\t', '\n', '\r']);
   let wide = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
   let narrow = &wide[..wide.find('\\').unwrap_or(wide.len())];
   let word = &narrow[..narrow.find(char::is_whitespace).unwrap_or(narrow.len())];
   let joined = narrow.replace(['\t', '\n', '\r'], "");
   let mut found = BTreeSet::new();
   for authority in [wide, narrow, word, joined.as_str()] {
      let first = authority
         .split_once('@')
         .map_or(authority, |(_, host)| host);
      let last = authority
         .rsplit_once('@')
         .map_or(authority, |(_, host)| host);
      for userless in [first, last] {
         let host = userless.split(':').next().unwrap_or_default();
         if host.is_empty() || host.contains(char::is_whitespace) {
            continue;
         }
         let named = host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-');
         found.insert(if named {
            UrlHost::Named(host.to_ascii_lowercase())
         } else {
            UrlHost::Unreadable
         });
      }
   }
   found
}

#[must_use]
pub fn url_hosts(url: &str) -> Option<BTreeSet<UrlHost>> {
   let (scheme, rest) = url.split_once(':')?;
   if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
      return None;
   }
   Some(readings(rest)).filter(|found| !found.is_empty())
}

#[must_use]
pub fn web_url(url: &str) -> bool {
   ["http://", "https://"].iter().any(|scheme| {
      url.get(..scheme.len())
         .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
   })
}

#[must_use]
pub fn url_host(url: &str) -> Option<String> {
   url_hosts(url)?.into_iter().find_map(|host| {
      match host {
         UrlHost::Named(name) => Some(name),
         UrlHost::Unreadable => None,
      }
   })
}

fn trimmed(original: &str, url: &str) -> bool {
   fn split(text: &str) -> (&str, &str, Option<&str>) {
      let (rest, fragment) = text
         .split_once('#')
         .map_or((text, None), |(rest, fragment)| (rest, Some(fragment)));
      let (base, query) = rest.split_once('?').unwrap_or((rest, ""));
      (base, query, fragment)
   }

   let (base, query, fragment) = split(original);
   let (trimmed_base, trimmed_query, trimmed_fragment) = split(url);
   if base != trimmed_base || fragment != trimmed_fragment {
      return false;
   }
   let mut pairs = query.split('&');
   trimmed_query
      .split('&')
      .filter(|pair| !pair.is_empty())
      .all(|kept| pairs.any(|pair| pair == kept))
}

fn query_cut(original: &str, url: &str) -> bool {
   let Some(at) = original.find('?') else {
      return false;
   };
   let (base, rest) = original.split_at(at);
   url.strip_prefix(base).is_some_and(|tail| tail.len() < rest.len() && rest.ends_with(tail))
}

#[derive(Default)]
pub struct Links(BTreeMap<String, BTreeSet<UrlHost>>);

impl Links {
   pub(crate) fn in_payload(text: &str) -> Self {
      let mut links = Self::default();
      if let Ok(value) = serde_json::from_str::<serde_json::Value>(text)
         && Strings(&mut links).deserialize(value).is_ok()
      {
         return links;
      }
      Self::default()
   }

   #[must_use]
   pub fn scan(text: &str) -> Self {
      let mut links = Self::default();
      let mut json = serde_json::Deserializer::from_str(text);
      let walked = Strings(&mut links)
         .deserialize(&mut json)
         .and_then(|()| json.end());
      if walked.is_err() {
         links = Self::default();
         links.plain(text);
      }
      links
   }

   fn plain(&mut self, text: &str) {
      let bytes = text.as_bytes();
      for (colon, _) in text.match_indices(':') {
         let scheme = |name: &str| {
            colon
               .checked_sub(name.len())
               .filter(|&start| bytes[start..colon].eq_ignore_ascii_case(name.as_bytes()))
         };
         let Some(start) = scheme("https").or_else(|| scheme("http")) else {
            continue;
         };
         let found = readings(&text[colon + 1..]);
         if found.is_empty() {
            continue;
         }
         let end = text[start..]
            .find(char::is_whitespace)
            .map_or(text.len(), |length| start + length);
         let url = text[start..end].trim_end_matches([
            '.', ',', '!', '?', ';', ':', ']', ')', '>', '"', '\'', '*', '~',
         ]);
         self.0.entry(url.to_owned()).or_default().extend(found);
      }
      for (at, _) in text.match_indices(BADGE) {
         let hex = text[at + BADGE.len()..]
            .split(|byte: char| !byte.is_ascii_hexdigit())
            .next()
            .unwrap_or_default();
         if let Some(target) = badge_target(hex) {
            self.plain(&target);
         }
      }
   }

   pub fn urls(&self) -> impl Iterator<Item = &str> {
      self.0.keys().map(String::as_str)
   }
}

struct Strings<'links>(&'links mut Links);

impl<'de> DeserializeSeed<'de> for Strings<'_> {
   type Value = ();

   fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
      deserializer.deserialize_any(self)
   }
}

impl<'de> Visitor<'de> for Strings<'_> {
   type Value = ();

   fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
      formatter.write_str("JSON")
   }

   fn visit_str<E>(self, text: &str) -> Result<(), E> {
      self.0.plain(text);
      Ok(())
   }

   fn visit_bool<E>(self, _: bool) -> Result<(), E> {
      Ok(())
   }

   fn visit_i64<E>(self, _: i64) -> Result<(), E> {
      Ok(())
   }

   fn visit_u64<E>(self, _: u64) -> Result<(), E> {
      Ok(())
   }

   fn visit_f64<E>(self, _: f64) -> Result<(), E> {
      Ok(())
   }

   fn visit_unit<E>(self) -> Result<(), E> {
      Ok(())
   }

   fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
      while seq.next_element_seed(Strings(&mut *self.0))?.is_some() {}
      Ok(())
   }

   fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
      while map.next_key_seed(Strings(&mut *self.0))?.is_some() {
         map.next_value_seed(Strings(&mut *self.0))?;
      }
      Ok(())
   }
}

impl Permissions {
   #[must_use]
   pub fn declared(&self) -> Vec<Permission> {
      match self {
         Self::Console => Vec::new(),
         Self::Declared(declared) => declared.iter().copied().collect(),
      }
   }

   #[must_use]
   pub fn allows(&self, permission: Permission) -> bool {
      match self {
         Self::Console => true,
         Self::Declared(declared) => {
            declared.contains(&permission)
               || (permission != Permission::Native && declared.contains(&Permission::Hooks))
         },
      }
   }

   #[must_use]
   pub fn fetch(&self, url: &str) -> bool {
      self.allows(Permission::Http) && url_hosts(url).is_some()
   }

   #[must_use]
   pub fn host(&self, host: &str) -> bool {
      discord_host(host) || self.allows(Permission::Http)
   }

   fn refused<'found>(&self, found: &'found BTreeSet<UrlHost>) -> Option<&'found UrlHost> {
      found.iter().find(|host| {
         match host {
            UrlHost::Named(name) => !self.host(name),
            UrlHost::Unreadable => !self.allows(Permission::Http),
         }
      })
   }
   #[must_use]
   pub fn image(&self, uri: &str) -> bool {
      let cleaned = uri
         .trim_start_matches(|c: char| c <= ' ' || c.is_whitespace())
         .replace(['\t', '\n', '\r'], "");
      let lower = cleaned.to_ascii_lowercase();
      if !["http:", "https:", "//"]
         .iter()
         .any(|scheme| lower.starts_with(scheme))
      {
         return true;
      }
      let mut links = Links::default();
      links.plain(&cleaned);
      !links.0.is_empty() && links.0.values().all(|found| self.refused(found).is_none())
   }

   #[must_use]
   pub fn link(&self, url: &str) -> bool {
      url.starts_with("discord://")
         || url_hosts(url).is_some_and(|found| self.refused(&found).is_none())
   }

   #[must_use]
   pub fn added(
      &self,
      before: &Links,
      after: &Links,
      seen: impl Fn(&str) -> bool,
   ) -> Option<UrlHost> {
      self.foreign(after, |url| {
         before.0.contains_key(url)
            || before.urls().any(|original| trimmed(original, url) || query_cut(original, url))
            || seen(url)
      })
   }

   #[must_use]
   pub fn points_anywhere(&self) -> bool {
      self.allows(Permission::Http)
   }

   #[must_use]
   pub fn foreign(&self, links: &Links, known: impl Fn(&str) -> bool) -> Option<UrlHost> {
      links
         .0
         .iter()
         .filter(|(url, _)| !known(url))
         .find_map(|(_, found)| self.refused(found))
         .cloned()
   }

   #[must_use]
   pub fn widened(&self, newer: &Self) -> Vec<Permission> {
      newer
         .declared()
         .into_iter()
         .filter(|&permission| !self.allows(permission))
         .collect()
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn links_off_discord_need_http() {
      let none = Permissions::Declared(BTreeSet::new());
      assert!(none.link("https://discord.com/channels/1/2"));
      assert!(none.link("discord://-/channels/1/2"));
      assert!(!none.link("https://lens.google.com/uploadbyurl?url=x"));
      assert!(!none.link("https://discord.com@example.com/"));
      assert!(!none.link("file:///C:/Windows/notepad.exe"));
      let http = Permissions::Declared(BTreeSet::from([Permission::Http]));
      assert!(http.link("https://lens.google.com/uploadbyurl?url=x"));
   }

   #[test]
   fn web_images_need_http_however_the_scheme_is_split() {
      let none = Permissions::Declared(BTreeSet::new());
      assert!(none.image("res://ic_mana_id"));
      assert!(!none.image("https://example.org/cover.png"));
      assert!(!none.image("h\nttps://example.org/cover.png"));
      assert!(!none.image("ht\ttp://example.org/cover.png"));
      assert!(!none.image("/\r\n/example.org/cover.png"));
      assert!(!none.image("\u{1}https://example.org/cover.png"));
      assert!(!none.image("\u{1f} //example.org/cover.png"));
      assert!(!none.image("h\nttps://example.org/cover.png#https://discord.com/"));
      let http = Permissions::Declared(BTreeSet::from([Permission::Http]));
      assert!(http.image("https://example.org/cover.png"));
      assert!(http.image("h\nttps://example.org/cover.png"));
   }

   #[test]
   fn a_plugin_that_points_anywhere_is_never_refused_a_link() {
      let before = Links::scan(r#"{"content":"hi"}"#);
      let after = Links::scan(
         r#"{"content":"https://example.org/ https://exa%6dple.org/ https://[::1]/ http://x.y"}"#,
      );
      for declared in [vec![], vec![Permission::Http], vec![Permission::Hooks]] {
         let permissions = Permissions::Declared(declared.into_iter().collect());
         assert_eq!(
            permissions.points_anywhere(),
            permissions.added(&before, &after, |_| false).is_none(),
            "{:?}",
            permissions.declared()
         );
      }
      assert!(Permissions::Console.points_anywhere());
   }

   #[test]
   fn hooks_do_not_imply_native_code() {
      let hooks = Permissions::Declared(BTreeSet::from([Permission::Hooks]));
      assert!(hooks.allows(Permission::Http));
      assert!(!hooks.allows(Permission::Native));
      assert_eq!(
         hooks.widened(&"// @permissions hooks native".parse().unwrap()),
         [Permission::Native]
      );
   }

   #[test]
   fn only_web_urls_count_as_pictures() {
      assert!(web_url("https://example.com/a.png"));
      assert!(web_url("HTTP://example.com/a.png"));
      assert!(!web_url("//example.com/a.png"));
      assert!(!web_url("images/folder.png"));
      assert!(!web_url("http:"));
   }


   #[test]
   fn cleaning_a_query_next_to_an_emoji_adds_no_link() {
      let permissions = Permissions::Declared([Permission::Rewrite].into_iter().collect());
      let scan = |content: &str| Links::scan(&serde_json::json!({ "content": content }).to_string());
      let before = scan("https://open.spotify.com/track/64E9qU0QbXng3vlzNOyNc1?si=cd249be931ae4711\u{1f600}");
      let cleaned = scan("https://open.spotify.com/track/64E9qU0QbXng3vlzNOyNc1\u{1f600}");
      assert!(permissions.added(&before, &cleaned, |_| false).is_none());
      let swapped = scan("https://open.spotify.com/track/other\u{1f600}");
      assert!(permissions.added(&before, &swapped, |_| false).is_some());
   }

}
