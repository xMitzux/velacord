use std::sync::LazyLock;

use super::{
   fold::skeleton,
   pattern::Pattern,
   url::hostname_of,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkLevel {
   Block,
   Warn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
   Grabber,
   Scam,
   Lookalike,
   Masked,
}

#[derive(Clone, Debug)]
pub struct LinkVerdict {
   pub level:  LinkLevel,
   pub kind:   LinkKind,
   pub host:   String,
   pub reason: String,
}

pub struct LinkContext<'a> {
   pub is_trusted:       &'a dyn Fn(&str) -> bool,
   pub is_scam_host:     &'a dyn Fn(&str) -> bool,
   pub grabbers:         &'a [String],
   pub check_lookalikes: bool,
   pub anchor_text:      Option<&'a str>,
}

pub const OFFICIAL_DOMAINS: &[&str] = &[
   "discord.com",
   "discord.gg",
   "discord.gift",
   "discord.media",
   "discord.co",
   "discord.new",
   "discord.dev",
   "discord.design",
   "discordapp.com",
   "discordapp.net",
   "discordstatus.com",
   "discordmerch.com",
   "dis.gd",
   "steamcommunity.com",
   "steampowered.com",
   "steamstatic.com",
   "steamusercontent.com",
   "steamcontent.com",
   "steamgames.com",
   "steam-chat.com",
   "steamdeck.com",
   "steamserver.net",
   "valvesoftware.com",
   "epicgames.com",
   "epicgames.dev",
   "epicgames.net",
   "epicgamescdn.com",
   "unrealengine.com",
   "fortnite.com",
   "roblox.com",
   "roblox.net",
   "roblox.us",
   "roblox.co.uk",
   "roblox.vn",
   "rbxcdn.com",
];

struct Brand {
   name:      &'static str,
   title:     &'static str,
   embedded:  bool,
   tolerance: usize,
}

const BRANDS: &[Brand] = &[
   Brand {
      name:      "discord",
      title:     "Discord",
      embedded:  false,
      tolerance: 2,
   },
   Brand {
      name:      "discordapp",
      title:     "Discord",
      embedded:  true,
      tolerance: 2,
   },
   Brand {
      name:      "steamcommunity",
      title:     "Steam",
      embedded:  true,
      tolerance: 2,
   },
   Brand {
      name:      "steampowered",
      title:     "Steam",
      embedded:  true,
      tolerance: 2,
   },
   Brand {
      name:      "epicgames",
      title:     "Epic Games",
      embedded:  true,
      tolerance: 1,
   },
   Brand {
      name:      "roblox",
      title:     "Roblox",
      embedded:  false,
      tolerance: 1,
   },
];

const RISK_WORDS: &[&str] = &[
   "nitro", "gift", "free", "promo", "claim", "airdrop", "giveaway", "reward", "drop", "boost",
   "verify", "login", "auth", "trade", "skin", "bonus", "event", "support", "secure", "account",
   "robux",
];
const BAITS: &[&str] = &["nitro", "robux", "vbucks"];
const NEAR_MISS_ALLOWLIST: &[&str] = &[
   "discogs", "discard", "disboard", "disco", "discos", "iscorp", "aiscore", "dscore",
];

pub fn edit_distance(a: &str, b: &str) -> usize {
   let a = a.chars().collect::<Vec<_>>();
   let b = b.chars().collect::<Vec<_>>();
   let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
   for (i, row) in d.iter_mut().enumerate() {
      row[0] = i;
   }
   for j in 0..=b.len() {
      d[0][j] = j;
   }
   for i in 1..=a.len() {
      for j in 1..=b.len() {
         let cost = usize::from(a[i - 1] != b[j - 1]);
         d[i][j] = (d[i - 1][j] + 1)
            .min(d[i][j - 1] + 1)
            .min(d[i - 1][j - 1] + cost);
         if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
            d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
         }
      }
   }
   d[a.len()][b.len()]
}

const BASE: u64 = 36;
const T_MIN: u64 = 1;
const T_MAX: u64 = 26;
const SKEW: u64 = 38;
const DAMP: u64 = 700;
const INITIAL_BIAS: u64 = 72;
const INITIAL_N: u64 = 128;

fn adapt(delta: u64, points: u64, first_time: bool) -> u64 {
   let mut delta = if first_time { delta / DAMP } else { delta >> 1 };
   delta += delta / points;
   let mut k = 0;
   while delta > ((BASE - T_MIN) * T_MAX) >> 1 {
      delta /= BASE - T_MIN;
      k += BASE;
   }
   k + ((BASE - T_MIN + 1) * delta) / (delta + SKEW)
}

fn digit_of(byte: u8) -> u64 {
   match byte {
      b'0'..=b'9' => u64::from(byte) - 22,
      b'A'..=b'Z' => u64::from(byte - b'A'),
      b'a'..=b'z' => u64::from(byte - b'a'),
      _ => BASE,
   }
}

pub fn punycode_decode(input: &str) -> Option<String> {
   let bytes = input.as_bytes();
   let basic = input.rfind('-').unwrap_or(0);
   let mut output = bytes[..basic]
      .iter()
      .map(|&b| u32::from(b))
      .collect::<Vec<_>>();
   let mut n = INITIAL_N;
   let mut bias = INITIAL_BIAS;
   let mut i: u64 = 0;
   let mut index = if basic > 0 { basic + 1 } else { 0 };
   while index < bytes.len() {
      let old_i = i;
      let mut w: u64 = 1;
      let mut k = BASE;
      loop {
         let digit = digit_of(*bytes.get(index)?);
         index += 1;
         if digit >= BASE {
            return None;
         }
         i = i.checked_add(digit.checked_mul(w)?)?;
         let t = if k <= bias {
            T_MIN
         } else if k >= bias + T_MAX {
            T_MAX
         } else {
            k - bias
         };
         if digit < t {
            break;
         }
         w = w.checked_mul(BASE - t)?;
         k += BASE;
      }
      let out = output.len() as u64 + 1;
      bias = adapt(i - old_i, out, old_i == 0);
      n = n.checked_add(i / out)?;
      i %= out;
      let at = usize::try_from(i).ok()?;
      output.insert(at, u32::try_from(n).ok()?);
      i += 1;
   }
   output.into_iter().map(char::from_u32).collect()
}

fn decode_label(label: &str) -> String {
   label
      .strip_prefix("xn--")
      .and_then(punycode_decode)
      .unwrap_or_else(|| label.to_owned())
}

pub fn is_under(host: &str, domain: &str) -> bool {
   host == domain
      || host
         .strip_suffix(domain)
         .is_some_and(|rest| rest.ends_with('.'))
}

pub fn is_official(host: &str) -> bool {
   OFFICIAL_DOMAINS.iter().any(|domain| is_under(host, domain))
}

pub fn matches_token(host: &str, token: &str) -> bool {
   if token.contains('.') {
      is_under(host, token)
   } else {
      host.split('.').any(|part| part == token)
   }
}

fn label_reason(label: &str) -> Option<String> {
   if label.chars().count() < 4 || label.chars().all(|ch| ch.is_ascii_digit()) {
      return None;
   }
   let flat = skeleton(label).replace(['-', '_'], "");
   let flat_len = flat.chars().count();

   for brand in BRANDS {
      let target = skeleton(brand.name);
      if label == brand.name {
         return Some(format!(
            "uses the {} name, but isn't a real {} domain",
            brand.title, brand.title
         ));
      }
      if flat == target {
         return Some(format!(
            "imitates \"{}\" with lookalike characters",
            brand.name
         ));
      }
      if flat.contains(&target) {
         if let Some(risk) = RISK_WORDS
            .iter()
            .find(|word| flat.contains(&skeleton(word)))
         {
            return Some(format!(
               "combines \"{}\" with \"{risk}\", a common scam pattern",
               brand.name
            ));
         }
         if brand.embedded {
            return Some(format!(
               "contains \"{}\", but isn't a real {} domain",
               brand.name, brand.title
            ));
         }
         continue;
      }
      if !NEAR_MISS_ALLOWLIST.contains(&label)
         && flat_len.abs_diff(target.chars().count()) <= brand.tolerance
         && edit_distance(&flat, &target) <= brand.tolerance
      {
         return Some(format!("looks like a misspelling of \"{}\"", brand.name));
      }
   }

   for bait in BAITS {
      if !flat.contains(&skeleton(bait)) {
         continue;
      }
      if let Some(risk) = RISK_WORDS
         .iter()
         .find(|word| *word != bait && flat.contains(&skeleton(word)))
      {
         return Some(format!(
            "looks like a fake {bait} offer (\"{bait}\" + \"{risk}\")"
         ));
      }
   }
   None
}

pub fn lookalike_reason(host: &str) -> Option<String> {
   let labels = host.split('.').map(decode_label).collect::<Vec<_>>();
   let Some((_, names)) = labels.split_last() else {
      return None;
   };
   names.iter().find_map(|label| label_reason(label))
}

static DOMAIN_TEXT: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::caseless(
      "^(?:https?:\\/\\/)?((?:[a-z0-9\u{a1}-\u{ffff}-]+\\.)+[a-z\u{a1}-\u{ffff}]{2,})(?::\\d+)?(?:[/?#]\\S*)?$",
   )
});

pub fn masked_link_reason(text: &str, href: &str) -> Option<String> {
   let shown_text = DOMAIN_TEXT.first(text.trim(), 1)?;
   let shown = hostname_of(&format!("http://{shown_text}"))?;
   let real = hostname_of(href)?;
   if is_under(&real, &shown) || is_under(&shown, &real) {
      return None;
   }
   Some(format!("the link text shows {shown}, but it opens {real}"))
}

pub fn check_link(url: &str, ctx: &LinkContext<'_>) -> Option<LinkVerdict> {
   let host = hostname_of(url)?;
   let verdict = |level, kind, reason: String| {
      Some(LinkVerdict {
         level,
         kind,
         host: host.clone(),
         reason,
      })
   };

   if ctx.grabbers.iter().any(|token| matches_token(&host, token)) {
      return verdict(
         LinkLevel::Block,
         LinkKind::Grabber,
         "a known IP-logger service".to_owned(),
      );
   }
   if (ctx.is_scam_host)(&host) {
      return verdict(
         LinkLevel::Block,
         LinkKind::Scam,
         "on the list of known scam and phishing sites".to_owned(),
      );
   }
   if !ctx.check_lookalikes || is_official(&host) || (ctx.is_trusted)(&host) {
      return None;
   }
   if let Some(reason) = lookalike_reason(&host) {
      return verdict(LinkLevel::Warn, LinkKind::Lookalike, reason);
   }
   if let Some(reason) = ctx
      .anchor_text
      .and_then(|text| masked_link_reason(text, url))
   {
      return verdict(LinkLevel::Warn, LinkKind::Masked, reason);
   }
   None
}

pub const DEFAULT_TRUSTED: &str = "discordapp.net, discordapp.com, discord.com, youtube.com, youtu.be, ytimg.com, twitter.com, x.com, twimg.com, tenor.com, giphy.com, imgur.com, redd.it, redditmedia.com, github.com, githubusercontent.com, wikimedia.org, spotify.com, scdn.co, twitch.tv, jtvnw.net, soundcloud.com, sndcdn.com";

pub const DEFAULT_GRABBERS: &str = "grabify, iplogger, ipgrab, 2no.co, yip.su, iplis.ru, blasze, curiouscat.club, ps3cfw.com, catsnthings.fun, catsnthings.com, whatstheirip, gyazo.nl, trkr.tk, ipgraber.ru, grabipz.com";

pub fn split_list(raw: &str) -> Vec<String> {
   raw.split(',')
      .map(|part| part.trim().to_lowercase())
      .filter(|part| !part.is_empty())
      .collect()
}

pub fn host_listed(host: &str, list: &[String]) -> bool {
   list.iter().any(|entry| is_under(host, entry))
}

static MASKED_MARKDOWN: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::with_flags(
      r"\[([^\[\]\n]{1,200})\]\(\s*<?(https?:\/\/[^\s<>()]+)>?(?:\s+[^)]*)?\)",
      "i",
   )
});

static URL_IN_TEXT: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::with_flags(r#"https?:\/\/[^\s<>)"']+"#, "i"));

pub struct FoundLink {
   pub url:    String,
   pub anchor: Option<String>,
}

pub fn links_in(content: &str) -> Vec<FoundLink> {
   let mut found = Vec::new();
   let anchors = MASKED_MARKDOWN.all(content, 1);
   let targets = MASKED_MARKDOWN.all(content, 2);
   for (anchor, url) in anchors.into_iter().zip(targets) {
      found.push(FoundLink {
         url:    url.to_owned(),
         anchor: Some(anchor.to_owned()),
      });
   }
   for url in URL_IN_TEXT.all(content, 0) {
      let url = url.trim_end_matches(['.', ',', '!', '?', ';', ':', ']', '*', '_', '~', '|', '>']);
      if !found.iter().any(|link| link.url == url) {
         found.push(FoundLink {
            url:    url.to_owned(),
            anchor: None,
         });
      }
   }
   found
}
