mod links;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Tree,
   app::{
      self,
      Level,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
   },
   rest,
};

const FRESH_MS: u64 = 600_000;
const REMEMBERED: usize = 300;
const RED: u32 = 0xFFF2_3F43;
const AMBER: u32 = 0xFFF0_A020;
const TLDS: &[&str] = &[
   "com", "net", "org", "gg", "io", "me", "co", "ru", "xyz", "app", "dev", "tv", "link", "site",
   "online", "store", "shop", "club", "top", "info", "us", "uk", "de", "fr", "tk", "ml", "ga",
   "cf", "gq", "pw", "cc", "biz", "live", "gift", "fun", "icu", "ly", "to", "su", "cn", "vip",
   "win", "click", "best", "life", "monster", "space", "website",
];

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "only_risky",
      title = "Only when something looks wrong",
      about = "Show the section only for profiles with an IP logger, a lookalike site or a hidden short link",
      usual = false
   )]
   only_risky: bool,
}

#[derive(Clone)]
struct Found {
   host: String,
   note: Option<(&'static str, u32)>,
}

thread_local! {
   static SECTION: RefCell<Option<Marker>> = const { RefCell::new(None) };
   static KNOWN: RefCell<HashMap<u64, (Vec<Found>, u64)>> = RefCell::default();
   static LOOKING: RefCell<HashSet<u64>> = RefCell::default();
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

fn judge(host: &str) -> Option<(&'static str, u32)> {
   if links::under_any(host, links::GRABBERS) {
      return Some(("IP logger", RED));
   }
   if host.split('.').any(|label| label.starts_with("xn--")) {
      return Some(("lookalike letters", RED));
   }
   if let Some(brand) = links::imitates(host) {
      return Some((brand_note(brand), RED));
   }
   if links::under_any(host, links::SHORTENERS) {
      return Some(("short link, target hidden", AMBER));
   }
   if links::is_ip_host(host) {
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

fn scan(texts: &[String]) -> Vec<Found> {
   let mut hosts = Vec::new();
   for text in texts {
      hosts.extend(links::links_in(text).into_iter().map(|link| link.host));
      hosts.extend(bare_hosts(text));
   }
   let mut seen = HashSet::new();
   hosts
      .into_iter()
      .filter(|host| seen.insert(host.clone()))
      .take(8)
      .map(|host| {
         Found {
            note: judge(&host),
            host,
         }
      })
      .collect()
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

async fn look_up(user: u64) -> Vec<Found> {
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
            pieces.push(Piece {
               text:    format!("{lead}{} ({note})", link.host),
               color:   Some(color),
               symbols: Vec::new(),
            })
         },
         None => {
            pieces.push(Piece {
               text:    format!("{lead}{}", link.host),
               color:   None,
               symbols: Vec::new(),
            })
         },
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
         .is_none_or(|(_, at)| app::clock().saturating_sub(*at) > FRESH_MS);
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
      Some(Drawing {
         pieces: pieces(&found),
         wash:   None,
      })
   }

   async fn later(_tag: u32, id: u64) {
      let found = look_up(id).await;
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
