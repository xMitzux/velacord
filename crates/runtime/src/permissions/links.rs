use std::{
   borrow::Cow,
   collections::{
      BTreeMap,
      BTreeSet,
   },
   fmt,
};

use serde::de::IgnoredAny;
use serde_json::Value;

use crate::shared::until;

const BADGE: &str = "phx_u_";
const ENDS_A_SENTENCE: [char; 15] = [
   '.', ',', '!', '?', ';', ':', ']', ')', '>', '"', '\'', '*', '~', '`', '|',
];
const VANISHING: [char; 3] = ['\t', '\n', '\r'];

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LinkHost {
   Named(String),
   Unreadable,
}

impl fmt::Display for LinkHost {
   fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
      f.write_str(match self {
         Self::Named(name) => name,
         Self::Unreadable => "a host written with escapes or brackets",
      })
   }
}

impl LinkHost {
   fn read(address: &str) -> Option<Self> {
      let host = until(address, &[':']);
      if host.is_empty() || host.contains(char::is_whitespace) {
         return None;
      }
      let plain = |ch: char| ch.is_ascii_alphanumeric() || ch == '-' || ch == '.';
      Some(if host.chars().all(plain) {
         Self::Named(host.to_ascii_lowercase())
      } else {
         Self::Unreadable
      })
   }
}

fn hosts_behind(scheme: &str) -> BTreeSet<LinkHost> {
   let address = scheme.trim_start_matches(|ch| ch == '/' || ch == '\\' || VANISHING.contains(&ch));
   let whole = until(address, &['/', '?', '#']);
   let short = until(whole, &['\\']);
   let word = short.split(char::is_whitespace).next().unwrap_or(short);
   let joined = short.replace(VANISHING, "");
   let mut hosts = BTreeSet::new();
   for address in [whole, short, word, &joined] {
      let after = |at: Option<usize>| at.map_or(address, |at| &address[at + 1..]);
      hosts.extend(LinkHost::read(after(address.find('@'))));
      hosts.extend(LinkHost::read(after(address.rfind('@'))));
   }
   hosts
}

#[must_use]
pub fn hosts_in_urls(url: &str) -> Option<BTreeSet<LinkHost>> {
   let (scheme, rest) = url.split_once(':')?;
   let is_web = ["https", "http"]
      .iter()
      .any(|web| web.eq_ignore_ascii_case(scheme));
   is_web
      .then(|| hosts_behind(rest))
      .filter(|hosts| !hosts.is_empty())
}

#[must_use]
pub fn host_in_url(url: &str) -> Option<String> {
   let hosts = hosts_in_urls(url)?.into_iter();
   let mut names = hosts.filter_map(|host| {
      match host {
         LinkHost::Named(name) => Some(name),
         LinkHost::Unreadable => None,
      }
   });
   names.next()
}

#[must_use]
pub fn is_web_address(url: &str) -> bool {
   let scheme = url.split_once("://").map(|(scheme, _)| scheme);
   scheme.is_some_and(|scheme| {
      ["https", "http"]
         .iter()
         .any(|web| web.eq_ignore_ascii_case(scheme))
   })
}

#[must_use]
pub fn where_badge_leads(hex: &str) -> Option<String> {
   let is_hex = hex.bytes().all(|byte| byte.is_ascii_hexdigit());
   if !is_hex || !hex.len().is_multiple_of(2) {
      return None;
   }
   let starts = (0..hex.len()).step_by(2);
   let bytes = starts.map(|at| u8::from_str_radix(&hex[at..at + 2], 16));
   let url = String::from_utf8(bytes.collect::<Result<_, _>>().ok()?).ok()?;
   url.starts_with("https://").then_some(url)
}

fn strings(json: &str) -> Option<Vec<Cow<'_, str>>> {
   serde_json::from_str::<IgnoredAny>(json).ok()?;
   let mut found = Vec::new();
   let mut rest = json;
   while let Some(start) = rest.find('"') {
      let text = &rest[start + 1..];
      let mut escaped = false;
      let mut plain = true;
      let end = text.bytes().position(|byte| {
         let ends = byte == b'"' && !escaped;
         escaped = byte == b'\\' && !escaped;
         plain &= byte != b'\\';
         ends
      })?;
      found.push(if plain {
         Cow::Borrowed(&text[..end])
      } else {
         let quoted = &rest[start..start + end + 2];
         Cow::Owned(serde_json::from_str(quoted).ok()?)
      });
      rest = &text[end + 1..];
   }
   Some(found)
}

struct Parts<'a> {
   address:  &'a str,
   query:    &'a str,
   fragment: Option<&'a str>,
}

impl<'a> Parts<'a> {
   fn of(url: &'a str) -> Self {
      let (url, fragment) = match url.split_once('#') {
         Some((url, fragment)) => (url, Some(fragment)),
         None => (url, None),
      };
      let (address, query) = url.split_once('?').unwrap_or((url, ""));
      Self {
         address,
         query,
         fragment,
      }
   }
}

fn has_fewer_parameters(url: &str, original: &str) -> bool {
   let (left, all) = (Parts::of(url), Parts::of(original));
   if left.address != all.address || left.fragment != all.fragment {
      return false;
   }
   let mut all = all.query.split('&');
   let mut left = left
      .query
      .split('&')
      .filter(|parameter| !parameter.is_empty());
   left.all(|parameter| all.any(|original| original == parameter))
}

fn lost_its_query(url: &str, original: &str) -> bool {
   let Some(query) = original.find('?').map(|at| &original[at..]) else {
      return false;
   };
   let left = url.strip_prefix(&original[..original.len() - query.len()]);
   left.is_some_and(|left| left.len() < query.len() && query.ends_with(left))
}

#[derive(Default)]
pub struct Links {
   found: BTreeMap<String, BTreeSet<LinkHost>>,
}

impl Links {
   #[must_use]
   pub fn scan(text: &str) -> Self {
      let Some(strings) = strings(text) else {
         return Self::in_text(text);
      };
      let mut links = Self::default();
      for string in strings {
         links.collect(&string);
      }
      links
   }

   pub(crate) fn inside(payload: &Value) -> Self {
      let mut links = Self::default();
      links.collect_all(payload);
      links
   }

   pub(crate) fn inside_payload(json: &str) -> Self {
      serde_json::from_str(json).map_or_else(|_| Self::default(), |payload| Self::inside(&payload))
   }

   pub(super) fn in_text(text: &str) -> Self {
      let mut links = Self::default();
      links.collect(text);
      links
   }

   fn collect_all(&mut self, payload: &Value) {
      match payload {
         Value::String(text) => self.collect(text),
         Value::Array(items) => items.iter().for_each(|item| self.collect_all(item)),
         Value::Object(fields) => {
            for (name, value) in fields {
               self.collect(name);
               self.collect_all(value);
            }
         },
         Value::Null | Value::Bool(_) | Value::Number(_) => {},
      }
   }

   fn collect(&mut self, text: &str) {
      for (colon, _) in text.match_indices(':') {
         let scheme = ["https", "http"].into_iter().find(|scheme| {
            let start = colon.checked_sub(scheme.len());
            let name = start.map(|start| &text.as_bytes()[start..colon]);
            name.is_some_and(|name| name.eq_ignore_ascii_case(scheme.as_bytes()))
         });
         let Some(scheme) = scheme else {
            continue;
         };
         let hosts = hosts_behind(&text[colon + 1..]);
         if !hosts.is_empty() {
            let mut words = text[colon - scheme.len()..].split_whitespace();
            let url = words.next().unwrap_or_default();
            let url = url.trim_end_matches(ENDS_A_SENTENCE).to_owned();
            self.found.entry(url).or_default().extend(hosts);
         }
      }
      for badge in text.split(BADGE).skip(1) {
         let digits = badge.bytes().take_while(u8::is_ascii_hexdigit).count();
         if let Some(url) = where_badge_leads(&badge[..digits]) {
            self.collect(&url);
         }
      }
   }

   pub fn urls(&self) -> impl Iterator<Item = &str> {
      self.found.keys().map(String::as_str)
   }

   pub(super) fn each(&self) -> impl Iterator<Item = (&str, &BTreeSet<LinkHost>)> {
      self.found.iter().map(|(url, hosts)| (url.as_str(), hosts))
   }

   pub(super) fn hosts(&self) -> impl Iterator<Item = &LinkHost> {
      self.found.values().flatten()
   }

   pub(super) fn vouch_for(&self, url: &str) -> bool {
      let shortened =
         |original| has_fewer_parameters(url, original) || lost_its_query(url, original);
      self.found.contains_key(url) || self.urls().any(shortened)
   }
}
