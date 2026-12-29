use crate::Options;

const CUSTOM: &str = "custom";
const TWITTER: [&str; 2] = ["x.com", "twitter.com"];
const INSTAGRAM: [&str; 1] = ["instagram.com"];
const TIKTOK: [&str; 1] = ["tiktok.com"];
const TIKTOK_SHORT_LINKS: [&str; 2] = ["vm", "vt"];
const SAME_PAGE: [&str; 3] = ["www", "m", "mobile"];

pub struct Swap {
   from: String,
   to:   String,
   kept: &'static [&'static str],
}

impl Swap {
   fn new(from: &str, to: &str) -> Self {
      Self {
         from: from.to_owned(),
         to:   to.to_owned(),
         kept: &[],
      }
   }

   pub fn apply(&self, host: &str) -> Option<String> {
      let before = host.strip_suffix(self.from.as_str())?;
      if before.is_empty() {
         return Some(self.to.clone());
      }
      let part = before.strip_suffix('.')?;
      if SAME_PAGE.contains(&part) {
         Some(self.to.clone())
      } else if self.kept.contains(&part) {
         Some(format!("{part}.{}", self.to))
      } else {
         None
      }
   }
}

fn domain_in(typed: &str) -> Option<String> {
   let lower = typed.trim().to_ascii_lowercase();
   let address = lower
      .split_once("://")
      .map_or(lower.as_str(), |(_, address)| address);
   let domain = address.split('/').next()?;
   let labels_are_fine = domain.split('.').all(|label| {
      !label.is_empty()
         && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
   });
   (domain.contains('.') && labels_are_fine).then(|| domain.to_owned())
}

fn mirror(typed: &str, picked: &str, fallback: &str) -> String {
   domain_in(typed).unwrap_or_else(|| {
      if picked == CUSTOM {
         fallback.to_owned()
      } else {
         picked.to_owned()
      }
   })
}

fn own_rules(typed: &str) -> impl Iterator<Item = Swap> {
   typed.split([',', '\n']).filter_map(|rule| {
      let (from, to) = rule.split_once('=')?;
      let from = domain_in(from)?;
      let to = domain_in(to)?;
      Some(Swap::new(from.strip_prefix("www.").unwrap_or(&from), &to))
   })
}

pub fn from_options(options: &Options) -> Vec<Swap> {
   let mut swaps = own_rules(&options.custom_rules).collect::<Vec<_>>();
   if options.twitter {
      let to = mirror(
         &options.custom_twitter_domain,
         options.twitter_domain.name(),
         "fixupx.com",
      );
      swaps.extend(TWITTER.map(|from| Swap::new(from, &to)));
   }
   if options.instagram {
      let to = mirror(
         &options.custom_instagram_domain,
         options.instagram_domain.name(),
         "kkinstagram.com",
      );
      swaps.extend(INSTAGRAM.map(|from| Swap::new(from, &to)));
   }
   if options.tiktok {
      let to = mirror(
         &options.custom_tiktok_domain,
         options.tiktok_domain.name(),
         "tnktok.com",
      );
      swaps.extend(TIKTOK.map(|from| {
         Swap {
            kept: &TIKTOK_SHORT_LINKS,
            ..Swap::new(from, &to)
         }
      }));
   }
   swaps
}
