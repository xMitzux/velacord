use std::{
   collections::{
      HashMap,
      HashSet,
   },
   net::Ipv4Addr,
};

use velacord_sdk::{
   Tree,
   app::{
      self,
      Level,
   },
   links,
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
   },
   rest,
   sites,
};

const FRESH_FOR: u64 = 600_000;
const REMEMBERED: usize = 300;
const RED: u32 = 0xFFF2_3F43;
const AMBER: u32 = 0xFFF0_A020;
const TLDS: &[&str] = &[
   "com", "net", "org", "gg", "io", "me", "co", "ru", "xyz", "app", "dev", "tv", "link", "site",
   "online", "store", "shop", "club", "top", "info", "us", "uk", "de", "fr", "tk", "ml", "ga",
   "cf", "gq", "pw", "cc", "biz", "live", "gift", "fun", "icu", "ly", "to", "su", "cn", "vip",
   "win", "click", "best", "life", "monster", "space", "website",
];

velacord_sdk::options! {
   only_risky as "only_risky" = switch(off),
      "Only when something looks wrong",
      "Show the section only for profiles with an IP logger, a lookalike site or a hidden short link";
}

#[derive(Clone)]
struct Found {
   host: String,
   note: Option<(&'static str, u32)>,
}

velacord_sdk::memory! {
   SECTION: Option<Marker>;
   KNOWN: HashMap<u64, (Vec<Found>, u64)>;
   LOOKING: HashSet<u64>;
}

fn bare_hosts(text: &str) -> Vec<String> {
   text
      .split(|letter: char| {
         letter.is_whitespace() || matches!(letter, '(' | ')' | '<' | '>' | '"' | '\'' | '|' | ',')
      })
      .filter(|token| !token.contains("://") && !token.contains('@'))
      .filter_map(|token| {
         let host = token
            .split(['/', '?', '#'])
            .next()?
            .trim_matches(|letter: char| !letter.is_alphanumeric())
            .to_lowercase();
         let labels = host.split('.').collect::<Vec<_>>();
         let tld = labels.last()?;
         let ok = labels.len() >= 2
            && TLDS.contains(tld)
            && labels.iter().all(|label| {
               !label.is_empty()
                  && label
                     .chars()
                     .all(|letter| letter.is_ascii_alphanumeric() || letter == '-')
            })
            && labels[labels.len() - 2].len() >= 2;
         ok.then_some(host)
      })
      .collect()
}

fn is_number_address(host: &str) -> bool {
   host.contains(':') || host.parse::<Ipv4Addr>().is_ok()
}

fn judge(host: &str) -> Option<(&'static str, u32)> {
   if sites::logs_visitors(host) {
      return Some(("IP logger", RED));
   }
   if host.split('.').any(|label| label.starts_with("xn--")) {
      return Some(("lookalike letters", RED));
   }
   if let Some(brand) = sites::pretends_to_be(host) {
      return Some((brand_note(brand), RED));
   }
   if sites::shortens(host) {
      return Some(("short link, target hidden", AMBER));
   }
   if is_number_address(host) {
      return Some(("bare IP address", AMBER));
   }
   None
}

fn brand_note(brand: &str) -> &'static str {
   match brand {
      "Steam" => "not the real Steam",
      "Epic Games" => "not the real Epic Games",
      "Roblox" => "not the real Roblox",
      "PayPal" => "not the real PayPal",
      "Discord Nitro" => "fake Nitro site",
      _ => "not the real Discord",
   }
}

const MOST_SITES: usize = 8;

fn scan(texts: &[String]) -> Vec<Found> {
   let mut found: Vec<Found> = Vec::new();
   for text in texts {
      let linked = links::find(text).into_iter().map(|link| link.host);
      for host in linked.chain(bare_hosts(text)) {
         if found.len() < MOST_SITES && found.iter().all(|known| known.host != host) {
            found.push(Found {
               note: judge(&host),
               host,
            });
         }
      }
   }
   found
}

fn texts_of(profile: &Tree) -> Vec<String> {
   let mut texts = Vec::new();
   for (part, key) in [
      ("user", "bio"),
      ("user_profile", "bio"),
      ("user_profile", "pronouns"),
      ("guild_member_profile", "bio"),
   ] {
      if let Some(text) = profile
         .field(part)
         .and_then(|part| part.field(key))
         .and_then(|text| text.as_text())
      {
         texts.push(text);
      }
   }
   if let Some(accounts) = profile.at("connected_accounts") {
      for account in accounts.items() {
         if let Some(name) = account.text("name")
            && account.text("type").as_deref() == Some("domain")
         {
            texts.push(name);
         }
      }
   }
   texts
}

async fn search_for(user: u64) -> Vec<Found> {
   let path =
      format!("/users/{user}/profile?with_mutual_guilds=false&with_mutual_friends_count=false");
   match rest::get(path).await {
      Ok(response) if response.status == 200 => {
         response
            .body
            .tree()
            .map(|profile| scan(&texts_of(&profile)))
            .unwrap_or_default()
      },
      Ok(response) => {
         app::log(
            Level::Debug,
            &format!("profile-link-check: HTTP {}", response.status),
         );
         Vec::new()
      },
      Err(err) => {
         app::log(Level::Debug, &format!("profile-link-check: {err:?}"));
         Vec::new()
      },
   }
}

fn pieces(found: &[Found]) -> Vec<Piece> {
   let mut pieces = Vec::new();
   for (at, link) in found.iter().enumerate() {
      let lead = if at == 0 { "" } else { "  ·  " };
      match link.note {
         Some((note, color)) => {
            pieces.push(Piece::words(format!("{lead}{} ({note})", link.host)).tinted(color))
         },
         None => pieces.push(Piece::words(format!("{lead}{}", link.host))),
      }
   }
   pieces
}

struct ProfileLinkCheck;

#[velacord_sdk::plugin(
   options: Options,
   description: "Shows the sites linked in someone's profile and warns about IP loggers, lookalike sites and hidden short links before you click",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ProfileLinkCheck {
   async fn start() -> Result<(), String> {
      let section = marks::add_section(0u32, "Links in profile", 40)?;
      SECTION.set(Some(section));
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      if app::me() == Some(id) {
         return None;
      }
      let known = KNOWN.with_borrow(|known| known.get(&id).cloned());
      let stale = known
         .as_ref()
         .is_none_or(|(_, at)| app::clock().saturating_sub(*at) > FRESH_FOR);
      if stale && LOOKING.with_borrow_mut(|looking| looking.insert(id)) {
         app::later(0u32, id);
      }
      let (found, _) = known?;
      if found.is_empty() {
         return None;
      }
      if Options::load().only_risky && !found.iter().any(|link| link.note.is_some()) {
         return None;
      }
      Some(Drawing::row(pieces(&found)))
   }

   async fn later(_tag: u32, id: u64) {
      let found = search_for(id).await;
      KNOWN.with_borrow_mut(|known| {
         if known.len() >= REMEMBERED {
            known.clear();
         }
         known.insert(id, (found, app::clock()));
      });
      LOOKING.with_borrow_mut(|looking| looking.remove(&id));
      SECTION.with_borrow(|section| {
         if let Some(section) = section {
            section.refresh(Some(id));
         }
      });
   }
}
