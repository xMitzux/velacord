use std::sync::Mutex;

use base64::{
   Engine as _,
   engine::general_purpose::STANDARD_NO_PAD,
};

use super::DiscordError;
use crate::shared::held;

const MOST: usize = 16;
const ONLY_THIS_REQUEST: [&str; 8] = [
   "accept-encoding",
   "connection",
   "content-length",
   "content-type",
   "host",
   "transfer-encoding",
   "x-audit-log-reason",
   "x-context-properties",
];

type Headers = Vec<(String, String)>;

#[derive(Clone)]
struct Session {
   base:       String,
   credential: String,
   headers:    Headers,
}

impl Session {
   fn from(url: &str, headers: &[(String, String)]) -> Option<Self> {
      let (base, _) = super::api(url)?;
      let named = |(name, _): &&(String, String)| name.eq_ignore_ascii_case("authorization");
      let (_, credential) = headers.iter().find(named)?;
      let lasts = |(name, _): &&(String, String)| {
         let mut others = ONLY_THIS_REQUEST.iter();
         !others.any(|other| other.eq_ignore_ascii_case(name))
      };
      Some(Self {
         base:       base.to_owned(),
         credential: credential.clone(),
         headers:    headers.iter().filter(lasts).cloned().collect(),
      })
   }
}

#[derive(Clone, Copy)]
pub enum Account<'a> {
   Latest,
   Holding(&'a dyn Fn(&str) -> bool),
}

struct Sessions {
   oldest_first: Vec<Session>,
}

static SESSIONS: Mutex<Sessions> = Mutex::new(Sessions::new());

impl Sessions {
   const fn new() -> Self {
      Self {
         oldest_first: Vec::new(),
      }
   }

   fn keep(&mut self, session: Session) {
      let sessions = &mut self.oldest_first;
      sessions.retain(|kept| kept.credential != session.credential);
      if sessions.len() == MOST {
         sessions.remove(0);
      }
      sessions.push(session);
   }

   fn of(&self, account: Account<'_>) -> Option<&Session> {
      let mut latest_first = self.oldest_first.iter().rev();
      match account {
         Account::Latest => latest_first.next(),
         Account::Holding(holds) => latest_first.find(|session| holds(&session.credential)),
      }
   }
}

pub(super) fn remember(url: &str, headers: &[(String, String)]) {
   let Some(session) = Session::from(url, headers) else {
      return;
   };
   let mut sessions = held(&SESSIONS);
   if sessions.oldest_first.is_empty() {
      log::info!("discord: API session found at {}", session.base);
   }
   sessions.keep(session);
}

#[must_use]
pub fn signed_in() -> bool {
   !held(&SESSIONS).oldest_first.is_empty()
}

#[must_use]
pub fn token_of(credential: &str, user: u64) -> bool {
   let token = credential.strip_prefix("Bot ").unwrap_or(credential);
   let owner = token.split('.').next().unwrap_or(token);
   owner.trim_end_matches('=') == STANDARD_NO_PAD.encode(user.to_string())
}

pub fn session_request(
   account: Account<'_>,
   path: &str,
   headers: Headers,
) -> Result<(String, Headers), DiscordError> {
   if !path.starts_with('/') {
      let path = path.to_owned();
      return Err(DiscordError::Path { path });
   }
   let session = held(&SESSIONS).of(account).cloned();
   let session = session.ok_or(DiscordError::NoSession)?;
   let replaced = |name: &str| {
      headers
         .iter()
         .any(|(own, _)| own.eq_ignore_ascii_case(name))
   };
   let mut merged = session.headers;
   merged.retain(|(name, _)| !replaced(name));
   merged.extend(headers);
   Ok((session.base + path, merged))
}

#[cfg(test)]
mod tests {
   use super::*;

   const URL: &str = "https://discord.com/api/v9/users/@me";

   fn headers(list: &[(&str, &str)]) -> Headers {
      let owned = list
         .iter()
         .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()));
      owned.collect()
   }

   fn sessions(credentials: &[&str]) -> Sessions {
      let mut sessions = Sessions::new();
      for credential in credentials {
         let headers = headers(&[("Authorization", credential), ("x-super-properties", "p")]);
         sessions.keep(Session::from(URL, &headers).unwrap());
      }
      sessions
   }

   fn found(sessions: &Sessions, holds: impl Fn(&str) -> bool) -> Option<&str> {
      let session = sessions.of(Account::Holding(&holds))?;
      Some(&session.credential)
   }

   #[test]
   fn an_account_gets_its_own_session_whoever_spoke_last() {
      let token = |user: u64| format!("{}.time.check", STANDARD_NO_PAD.encode(user.to_string()));
      let (shown, hidden) = (110_000_000_000_000_001, 110_000_000_000_000_002);
      let sessions = sessions(&[&token(shown), &token(hidden)]);
      assert_eq!(
         sessions.of(Account::Latest).unwrap().credential,
         token(hidden)
      );
      for user in [shown, hidden] {
         assert_eq!(
            found(&sessions, |own| token_of(own, user)),
            Some(&*token(user))
         );
      }
      assert_eq!(found(&sessions, |own| token_of(own, 1)), None);
   }

   #[test]
   fn a_token_names_its_owner() {
      let owner = STANDARD_NO_PAD.encode("42");
      for token in [
         format!("{owner}.a.b"),
         format!("Bot {owner}==.a"),
         owner.clone(),
      ] {
         assert!(token_of(&token, 42), "{token}");
         assert!(!token_of(&token, 4), "{token}");
      }
      assert!(!token_of("", 0));
   }

   #[test]
   fn a_new_token_is_used_next_to_the_old_one() {
      let sessions = sessions(&["a-1", "b-1", "a-2", "b-1"]);
      let kept = sessions
         .oldest_first
         .iter()
         .map(|session| &*session.credential);
      assert_eq!(kept.collect::<Vec<_>>(), ["a-1", "a-2", "b-1"]);
      assert_eq!(found(&sessions, |own| own.starts_with("a-")), Some("a-2"));
   }

   #[test]
   fn only_the_last_sessions_are_kept() {
      let names = (0..=MOST)
         .map(|number| number.to_string())
         .collect::<Vec<_>>();
      let sessions = sessions(&names.iter().map(String::as_str).collect::<Vec<_>>());
      assert_eq!(sessions.oldest_first.len(), MOST);
      assert_eq!(sessions.oldest_first[0].credential, "1");
   }

   #[test]
   fn a_session_keeps_only_what_every_request_sends() {
      let sent = headers(&[
         ("Host", "discord.com"),
         ("AUTHORIZATION", "a"),
         ("Content-Type", "text/plain"),
         ("x-locale", "de"),
      ]);
      let session = Session::from(URL, &sent).unwrap();
      assert_eq!(session.base, "https://discord.com/api/v9");
      assert_eq!(
         session.headers,
         headers(&[("AUTHORIZATION", "a"), ("x-locale", "de")])
      );
      assert!(Session::from(URL, &headers(&[("x-locale", "de")])).is_none());
      assert!(Session::from("https://example.org/", &sent).is_none());
   }
}
