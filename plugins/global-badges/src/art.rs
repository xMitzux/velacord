use std::hash::{
   DefaultHasher,
   Hasher,
};

const HOSTS: [&str; 7] = [
   "velacord.dev",
   "cdn.discordapp.com",
   "badges.vencord.dev",
   "codeberg.org",
   "gb.obamabot.me",
   "nekocord.dev",
   "paicord.llsc12.me",
];
const LIST_DOMAIN: &str = ".equicord.org";
const SECURE: &str = "https://";
const PACKED_MARK: &str = "phx_u_";
const PACKED_FOLDER: &str = "https://cdn.discordapp.com/badge-icons/";
const MOVING: [&str; 2] = [".gif", ".webp"];
const FIRST_NUMBER: u64 = 900_000;
const NUMBERS: u64 = 1_000_000_000;

pub fn allowed(address: &str) -> bool {
   let Some((scheme, rest)) = address.split_at_checked(SECURE.len()) else {
      return false;
   };
   if !scheme.eq_ignore_ascii_case(SECURE) {
      return false;
   }
   let server = rest.split(['/', '?', '#']).next().unwrap_or(rest);
   if server.contains('@') {
      return false;
   }
   let host = server
      .split(':')
      .next()
      .unwrap_or(server)
      .to_ascii_lowercase();
   host.len() < rest.len() && known_host(&host)
}

fn known_host(host: &str) -> bool {
   let plain = host
      .bytes()
      .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'));
   plain
      && (HOSTS.contains(&host)
         || host
            .strip_suffix(LIST_DOMAIN)
            .is_some_and(|sub| !sub.is_empty()))
}

pub fn number(address: &str) -> u64 {
   let mut hasher = DefaultHasher::new();
   hasher.write(address.as_bytes());
   FIRST_NUMBER + hasher.finish() % NUMBERS
}

pub fn packed(address: &str) -> String {
   address
      .bytes()
      .fold(PACKED_MARK.to_owned(), |mut name, byte| {
         name.extend(
            [byte >> 4, byte & 15].map(|half| char::from(b"0123456789abcdef"[usize::from(half)])),
         );
         name
      })
}

pub fn still_address(address: &str) -> String {
   format!("{PACKED_FOLDER}{}.png", packed(address))
}

pub fn moving_address(address: &str) -> Option<String> {
   moves(address).then(|| format!("{PACKED_FOLDER}{}.gif", packed(address)))
}

fn moves(address: &str) -> bool {
   let address = address.to_lowercase();
   MOVING.iter().any(|ending| {
      address.match_indices(ending).any(|(at, _)| {
         matches!(
            address.as_bytes().get(at + ending.len()),
            None | Some(b'?' | b'#')
         )
      })
   })
}

#[cfg(test)]
mod tests {
   use super::{
      FIRST_NUMBER,
      NUMBERS,
      allowed,
      moving_address,
      number,
      packed,
      still_address,
   };

   #[test]
   fn pictures_come_from_known_hosts_only() {
      let wrong = |list: &str, wanted: bool| {
         let mut links = list.lines().map(str::trim);
         links
            .find(|link| allowed(link) != wanted)
            .map(str::to_owned)
      };
      let known = "https://velacord.dev/badges/owner.png
                   HTTPS://velacord.dev/badges/owner.png
                   https://velacord.dev:443/a.png
                   https://velacord.dev?a
                   https://badges.equicord.org/a.png
                   https://a.b.equicord.org/a@b.png
                   https://codeberg.org#a";
      let other = "
                   https://
                   http://velacord.dev/a.png
                   https://velacord.dev
                   https://velacord.dev:x@other.site/a.png
                   https://velacord.dev@other.site/a.png
                   https://velacord.dev.other.site/a.png
                   https://notvelacord.dev/a.png
                   https://equicord.org/a.png
                   https://.equicord.org/a.png
                   https://notequicord.org/a.png
                   https://other.site\\.equicord.org/a.png
                   https://example.com/https://velacord.dev/a.png
                   \u{e4}\u{e4}\u{e4}\u{e4}\u{e4}";
      assert_eq!(wrong(known, true), None);
      assert_eq!(wrong(other, false), None);
   }

   #[test]
   fn an_address_is_packed_byte_for_byte() {
      assert_eq!(packed("https:/\u{fc}"), "phx_u_68747470733a2fc3bc");
      assert_eq!(
         still_address("a"),
         "https://cdn.discordapp.com/badge-icons/phx_u_61.png"
      );
   }

   #[test]
   fn only_moving_pictures_get_a_second_address() {
      let address = "https://cdn.discordapp.com/badge-icons/phx_u_612e676966.gif";
      assert_eq!(moving_address("a.gif").as_deref(), Some(address));
      let moves = |end: &str| moving_address(&format!("https://a/{end}")).is_some();
      assert!(moves("b.WEBP?size=128") && moves("b.gif#c") && moves("b.webp/c.gif"));
      assert!(!moves("b.png") && !moves("b.gifs") && !moves("b.webp/c.png"));
      assert_eq!(moving_address(""), None);
   }

   #[test]
   fn a_picture_keeps_its_number() {
      let first = number("https://velacord.dev/badges/owner.png");
      assert_eq!(first, number("https://velacord.dev/badges/owner.png"));
      assert_ne!(first, number("https://velacord.dev/badges/user.png"));
      assert!((FIRST_NUMBER..FIRST_NUMBER + NUMBERS).contains(&first));
   }
}
