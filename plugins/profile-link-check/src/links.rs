#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
   pub start: usize,
   pub end:   usize,
   pub url:   String,
   pub host:  String,
}

fn stops(letter: char) -> bool {
   letter.is_whitespace() || matches!(letter, '<' | '>' | '"' | '`' | '|' | '{' | '}' | '\\' | '^')
}

fn trim_tail(url: &str) -> &str {
   let mut url = url;
   loop {
      let Some(last) = url.chars().last() else {
         return url;
      };
      let cut = match last {
         '.' | ',' | ';' | ':' | '!' | '?' | '*' | '_' | '~' | '\'' => true,
         ')' => url.matches('(').count() < url.matches(')').count(),
         ']' => url.matches('[').count() < url.matches(']').count(),
         _ => false,
      };
      if !cut {
         return url;
      }
      url = &url[..url.len() - last.len_utf8()];
   }
}

pub fn host_of(url: &str) -> String {
   let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
   let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
   let authority = authority
      .rsplit_once('@')
      .map_or(authority, |(_, host)| host);
   let host = if authority.starts_with('[') {
      authority
         .split(']')
         .next()
         .unwrap_or_default()
         .trim_start_matches('[')
   } else {
      authority.split(':').next().unwrap_or_default()
   };
   host.trim_end_matches('.').to_lowercase()
}

pub fn links_in(text: &str) -> Vec<Link> {
   let lower = text.to_ascii_lowercase();
   let mut found = Vec::new();
   let mut from = 0;
   while from < lower.len() {
      let next = ["https://", "http://"]
         .iter()
         .filter_map(|scheme| lower[from..].find(scheme).map(|at| from + at))
         .min();
      let Some(start) = next else {
         break;
      };
      let end = text[start..]
         .char_indices()
         .find(|(_, letter)| stops(*letter))
         .map_or(text.len(), |(at, _)| start + at);
      let url = trim_tail(&text[start..end]);
      let end = start + url.len();
      let host = host_of(url);
      if !host.is_empty() {
         found.push(Link {
            start,
            end,
            url: url.to_owned(),
            host,
         });
      }
      from = end.max(start + 1);
   }
   found
}

pub fn is_under(host: &str, domain: &str) -> bool {
   host == domain || host.ends_with(&format!(".{domain}"))
}

pub fn under_any(host: &str, domains: &[&str]) -> bool {
   domains.iter().any(|domain| is_under(host, domain))
}

pub fn is_ip_host(host: &str) -> bool {
   host.contains(':')
      || (host.split('.').count() == 4 && host.split('.').all(|part| part.parse::<u8>().is_ok()))
}

pub const SHORTENERS: &[&str] = &[
   "bit.ly",
   "bitly.com",
   "tinyurl.com",
   "t.co",
   "goo.gl",
   "ow.ly",
   "is.gd",
   "v.gd",
   "buff.ly",
   "cutt.ly",
   "rebrand.ly",
   "shorturl.at",
   "rb.gy",
   "t.ly",
   "tiny.cc",
   "s.id",
   "lnkd.in",
   "shorte.st",
   "adf.ly",
   "linktr.ee",
   "bl.ink",
   "short.io",
   "qrco.de",
   "tr.ee",
   "surl.li",
   "clck.ru",
   "u.to",
   "x.gd",
   "urlz.fr",
   "1url.cz",
];

pub const GRABBERS: &[&str] = &[
   "grabify.link",
   "iplogger.org",
   "iplogger.com",
   "iplogger.ru",
   "iplogger.co",
   "iplogger.info",
   "2no.co",
   "yip.su",
   "ps3cfw.com",
   "blasze.com",
   "blasze.tk",
   "ipgrabber.ru",
   "lovebird.guru",
   "trulove.guru",
   "dateing.club",
   "otherhalf.life",
   "shrekis.life",
   "datasig.io",
   "datauth.io",
   "headshot.monster",
   "gaming-at-my.best",
   "progaming.monster",
   "yourmy.monster",
   "screenshare.host",
   "imageshare.best",
   "screenshot.best",
   "gamingfun.me",
   "catsnthing.com",
   "fortnitechat.site",
   "fortnight.space",
   "freegiftcards.co",
   "stopify.co",
   "leancoding.co",
   "joinmy.site",
   "curiouscat.club",
   "iplis.ru",
   "02ip.ru",
   "ezstat.ru",
   "whatstheirip.com",
   "bmwforum.co",
   "canarytokens.com",
];

pub const OFFICIAL: &[&str] = &[
   "discord.com",
   "discord.gg",
   "discordapp.com",
   "discordapp.net",
   "discord.media",
   "discord.gift",
   "discord.new",
   "discordstatus.com",
   "dis.gd",
   "steampowered.com",
   "steamcommunity.com",
   "steamstatic.com",
   "epicgames.com",
   "roblox.com",
   "rbxcdn.com",
   "twitch.tv",
   "youtube.com",
   "youtu.be",
   "google.com",
   "microsoft.com",
   "paypal.com",
   "paypal.me",
];

pub const BRANDS: &[(&str, &str)] = &[
   ("discord", "Discord"),
   ("dlscord", "Discord"),
   ("disc0rd", "Discord"),
   ("nitro", "Discord Nitro"),
   ("steam", "Steam"),
   ("stearn", "Steam"),
   ("epicgames", "Epic Games"),
   ("roblox", "Roblox"),
   ("paypal", "PayPal"),
];

pub fn imitates(host: &str) -> Option<&'static str> {
   if under_any(host, OFFICIAL) {
      return None;
   }
   let squashed = host.replace(['-', '.'], "");
   BRANDS
      .iter()
      .find(|(word, _)| squashed.contains(word))
      .map(|(_, brand)| *brand)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn finds_links_and_hosts() {
      let found = links_in("look (https://Example.com/a_(b)). and http://x.y:80/z?q=1, ok");
      assert_eq!(found.len(), 2);
      assert_eq!(found[0].url, "https://Example.com/a_(b)");
      assert_eq!(found[0].host, "example.com");
      assert_eq!(found[1].host, "x.y");
   }

   #[test]
   fn spots_imitations() {
      assert_eq!(imitates("steamcommunity.com"), None);
      assert_eq!(imitates("steam-communitty.ru"), Some("Steam"));
      assert_eq!(imitates("example.org"), None);
   }
}
