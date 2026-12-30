use crate::links::is_under;

const LOGGERS: [&str; 41] = [
   "02ip.ru",
   "2no.co",
   "blasze.com",
   "blasze.tk",
   "bmwforum.co",
   "canarytokens.com",
   "catsnthing.com",
   "curiouscat.club",
   "datasig.io",
   "datauth.io",
   "dateing.club",
   "ezstat.ru",
   "fortnight.space",
   "fortnitechat.site",
   "freegiftcards.co",
   "gaming-at-my.best",
   "gamingfun.me",
   "grabify.link",
   "headshot.monster",
   "imageshare.best",
   "ipgrabber.ru",
   "iplis.ru",
   "iplogger.co",
   "iplogger.com",
   "iplogger.info",
   "iplogger.org",
   "iplogger.ru",
   "joinmy.site",
   "leancoding.co",
   "lovebird.guru",
   "otherhalf.life",
   "progaming.monster",
   "ps3cfw.com",
   "screenshare.host",
   "screenshot.best",
   "shrekis.life",
   "stopify.co",
   "trulove.guru",
   "whatstheirip.com",
   "yip.su",
   "yourmy.monster",
];

const SHORT: [&str; 30] = [
   "1url.cz",
   "adf.ly",
   "bit.ly",
   "bitly.com",
   "bl.ink",
   "buff.ly",
   "clck.ru",
   "cutt.ly",
   "goo.gl",
   "is.gd",
   "linktr.ee",
   "lnkd.in",
   "ow.ly",
   "qrco.de",
   "rb.gy",
   "rebrand.ly",
   "s.id",
   "short.io",
   "shorte.st",
   "shorturl.at",
   "surl.li",
   "t.co",
   "t.ly",
   "tiny.cc",
   "tinyurl.com",
   "tr.ee",
   "u.to",
   "urlz.fr",
   "v.gd",
   "x.gd",
];

const REAL: [&str; 22] = [
   "dis.gd",
   "discord.com",
   "discord.gg",
   "discord.gift",
   "discord.media",
   "discord.new",
   "discordapp.com",
   "discordapp.net",
   "discordstatus.com",
   "epicgames.com",
   "google.com",
   "microsoft.com",
   "paypal.com",
   "paypal.me",
   "rbxcdn.com",
   "roblox.com",
   "steamcommunity.com",
   "steampowered.com",
   "steamstatic.com",
   "twitch.tv",
   "youtu.be",
   "youtube.com",
];

const BRANDS: [(&str, &str); 9] = [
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

fn is_one_of(host: &str, sites: &[&str]) -> bool {
   sites.iter().any(|site| is_under(host, site))
}

#[must_use]
pub fn logs_visitors(host: &str) -> bool {
   is_one_of(host, &LOGGERS)
}

#[must_use]
pub fn shortens(host: &str) -> bool {
   is_one_of(host, &SHORT)
}

#[must_use]
pub fn pretends_to_be(host: &str) -> Option<&'static str> {
   if is_one_of(host, &REAL) {
      return None;
   }
   let letters: String = host
      .chars()
      .filter(|letter| !matches!(letter, '-' | '.'))
      .collect();
   let (_, brand) = BRANDS.iter().find(|(word, _)| letters.contains(word))?;
   Some(brand)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_name_that_only_looks_right_is_noticed() {
      for (host, brand) in [
         ("cdn.discordapp.com", None),
         ("discord.com.evil.example", Some("Discord")),
         ("dis-cord-nitro.example", Some("Discord")),
         ("ste-am.example", Some("Steam")),
         ("a.example", None),
      ] {
         assert_eq!(pretends_to_be(host), brand, "{host}");
      }
   }

   #[test]
   fn subdomains_belong_to_their_site() {
      assert!(logs_visitors("www.grabify.link") && !logs_visitors("notgrabify.link"));
      assert!(shortens("bit.ly") && !shortens("rabbit.ly"));
   }
}
