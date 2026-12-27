use std::{
   hash::{
      BuildHasher as _,
      RandomState,
   },
   sync::OnceLock,
};

use super::{
   FORBIDDEN,
   Reply,
   Request,
   err,
};

pub(super) static TOKEN: OnceLock<String> = OnceLock::new();

const COOKIE: &str = "velacord_token";
const HEADER: &str = "x-velacord-token";

#[must_use]
pub fn random_token() -> String {
   let random = RandomState::new();
   let [first, second] = [0_u8, 1].map(|half| random.hash_one(half));
   format!("{first:016x}{second:016x}")
}

pub(super) fn check(request: &Request, port: u16) -> Result<Option<String>, Reply> {
   if !is_from_here(request, port) {
      return Err(err(FORBIDDEN, "loopback origin only"));
   }
   let Some(token) = TOKEN.get() else {
      return Ok(None);
   };
   match given(request, token) {
      Some(Given::InAddress) => {
         let cookie = format!("{COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/");
         Ok(Some(cookie))
      },
      Some(Given::Elsewhere) => Ok(None),
      None => Err(err(FORBIDDEN, "missing debug shell token")),
   }
}

fn is_from_here(request: &Request, port: u16) -> bool {
   let fits = |header: &str, is_fine: &dyn Fn(&str) -> bool| {
      request.header(header).is_none_or(|value| is_fine(value))
   };
   fits("host", &is_this_device)
      && fits("origin", &|origin| is_own_page(origin, port))
      && fits("sec-fetch-site", &|site| {
         ["same-origin", "none"]
            .iter()
            .any(|own| site.eq_ignore_ascii_case(own))
      })
}

fn is_this_device(host: &str) -> bool {
   let name = host.split_once(':').map_or(host, |(name, _)| name);
   name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost")
}

fn is_own_page(origin: &str, port: u16) -> bool {
   let host = origin.strip_prefix("http://");
   let parts = host.and_then(|host| host.rsplit_once(':'));
   parts.is_some_and(|(name, at)| {
      !name.contains(':') && is_this_device(name) && at.parse() == Ok(port)
   })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Given {
   InAddress,
   Elsewhere,
}

fn given(request: &Request, token: &str) -> Option<Given> {
   let is_right = |value: Option<&str>| value.is_some_and(|value| is_same(value, token));
   let mut query = request.query.split('&');
   if query.any(|pair| is_right(pair.strip_prefix("token="))) {
      return Some(Given::InAddress);
   }
   let cookies = request.header("cookie").unwrap_or_default().split(';');
   let mut cookies = cookies.filter_map(|cookie| cookie.trim().split_once('='));
   let right = is_right(request.header(HEADER))
      || cookies.any(|(name, value)| name == COOKIE && is_right(Some(value)));
   right.then_some(Given::Elsewhere)
}

fn is_same(value: &str, token: &str) -> bool {
   let differs = |(a, b): (u8, u8)| a ^ b;
   let differences = value.bytes().zip(token.bytes()).map(differs);
   value.len() == token.len() && differences.fold(0, std::ops::BitOr::bitor) == 0
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_pages_of_this_shell_are_let_in() {
      let let_in = |headers: &[(&str, &str)]| is_from_here(&Request::with("", headers), 4242);
      let fine = [
         ("Host", "127.0.0.1:4242"),
         ("Host", "LocalHost"),
         ("Origin", "http://127.0.0.1:4242"),
         ("Origin", "http://localhost:4242"),
         ("Sec-Fetch-Site", "same-origin"),
         ("Sec-Fetch-Site", "none"),
      ];
      assert!(let_in(&[]));
      assert!(let_in(&fine));
      let strange = [
         ("Host", "evil.example:4242"),
         ("Host", ""),
         ("Origin", "http://localhost:3000"),
         ("Origin", "http://localhost"),
         ("Origin", "null"),
         ("Origin", "https://localhost:4242"),
         ("Origin", "https://evil.example"),
         ("Origin", "http://127.0.0.1.evil.example:4242"),
         ("Origin", "http://localhost:80:4242"),
         ("Sec-Fetch-Site", "same-site"),
         ("Sec-Fetch-Site", "cross-site"),
      ];
      for header in strange {
         assert!(!let_in(&[header]), "{header:?}");
      }
   }

   #[test]
   fn the_token_counts_in_the_address_a_header_or_a_cookie() {
      let given =
         |query: &str, headers: &[(&str, &str)]| given(&Request::with(query, headers), "abc123");
      assert_eq!(given("x=1&token=abc123", &[]), Some(Given::InAddress));
      let cookie = ("Cookie", "a=b; velacord_token=abc123");
      assert_eq!(given("token=no", &[cookie]), Some(Given::Elsewhere));
      let header = ("X-Velacord-Token", "abc123");
      assert_eq!(given("", &[header]), Some(Given::Elsewhere));
      assert_eq!(given("token=abc12", &[]), None);
      assert_eq!(given("xtoken=abc123", &[]), None);
      assert_eq!(given("", &[("Cookie", "velacord_tokenx=abc123")]), None);
      assert_eq!(given("", &[]), None);
   }

   #[test]
   fn tokens_are_random() {
      let tokens = [random_token(), random_token()];
      assert_ne!(tokens[0], tokens[1]);
      for token in tokens {
         assert_eq!(token.len(), 32);
         assert_ne!(token[..16], token[16..]);
      }
   }
}
