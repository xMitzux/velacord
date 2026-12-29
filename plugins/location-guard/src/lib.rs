use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Verdict,
   app,
   screen,
   typing::{
      self,
      Moment,
   },
};

const CONFIRM_MS: u64 = 60_000;
const RESTORE: u32 = 1;
const RESTORE_DELAY_MS: u32 = 300;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "coordinates",
      title = "GPS coordinates",
      about = "Hold back messages with a pair of map coordinates, like 52.52003, 13.40495",
      usual = true
   )]
   coordinates: bool,
   #[option(
      key = "maps",
      title = "Map links",
      about = "Hold back links to a place on Google Maps, Apple Maps, OpenStreetMap, Bing Maps or Waze",
      usual = true
   )]
   maps:        bool,
   #[option(
      key = "words",
      title = "what3words addresses",
      about = "Hold back three word addresses like ///filled.count.soap, which point to a spot of 3 by 3 meters",
      usual = true
   )]
   words:       bool,
   #[option(
      key = "dms",
      title = "Also in DMs",
      about = "Check messages in direct messages and group chats too, not only in servers",
      usual = false
   )]
   dms:         bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Found {
   Coordinates,
   MapLink,
   ThreeWords,
}

impl Found {
   const fn words(self) -> &'static str {
      match self {
         Self::Coordinates => "GPS coordinates",
         Self::MapLink => "a map link to a place",
         Self::ThreeWords => "a what3words address",
      }
   }
}

struct Held {
   text:    String,
   channel: Option<u64>,
   at:      u64,
}

thread_local! {
   static HOOK: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
   static RESTORING: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn number_at(text: &[u8], start: usize) -> Option<(f64, usize, usize)> {
   let mut at = start;
   if at < text.len() && (text[at] == b'-' || text[at] == b'+') {
      at += 1;
   }
   let whole = at;
   while at < text.len() && text[at].is_ascii_digit() {
      at += 1;
   }
   if at == whole || at - whole > 3 || at >= text.len() || text[at] != b'.' {
      return None;
   }
   at += 1;
   let fraction = at;
   while at < text.len() && text[at].is_ascii_digit() {
      at += 1;
   }
   let decimals = at - fraction;
   let value = std::str::from_utf8(&text[start..at])
      .ok()?
      .parse::<f64>()
      .ok()?;
   Some((value, decimals, at))
}

fn has_coordinates(text: &str) -> bool {
   let bytes = text.as_bytes();
   let mut at = 0;
   while at < bytes.len() {
      let starts = (bytes[at].is_ascii_digit() || bytes[at] == b'-')
         && (at == 0
            || !(bytes[at - 1].is_ascii_alphanumeric()
               || bytes[at - 1] == b'.'
               || bytes[at - 1] == b'/'));
      if starts && let Some((lat, lat_decimals, after)) = number_at(bytes, at) {
         let mut next = after;
         while next < bytes.len() && bytes[next] == b' ' {
            next += 1;
         }
         if next < bytes.len() && (bytes[next] == b',' || bytes[next] == b';') {
            next += 1;
            while next < bytes.len() && bytes[next] == b' ' {
               next += 1;
            }
            if let Some((lng, lng_decimals, end)) = number_at(bytes, next) {
               let clean_end =
                  end >= bytes.len() || !(bytes[end].is_ascii_digit() || bytes[end] == b'.');
               if lat_decimals >= 4
                  && lng_decimals >= 4
                  && clean_end
                  && lat.abs() <= 90.0
                  && lng.abs() <= 180.0
                  && (lat.abs() > 0.5 || lng.abs() > 0.5)
               {
                  return true;
               }
            }
         }
         at = after;
         continue;
      }
      at += 1;
   }
   false
}

fn has_map_link(lower: &str) -> bool {
   let pinned = |marker: &str| lower.contains(marker);
   let google = (lower.contains("google.")
      && lower.contains("/maps")
      && (pinned("/@") || pinned("/place/") || pinned("?q=") || pinned("&q=") || pinned("ll=")))
      || lower.contains("maps.app.goo.gl/")
      || lower.contains("goo.gl/maps/")
      || lower.contains("maps.google.");
   let apple = lower.contains("maps.apple.com/")
      && (pinned("ll=") || pinned("q=") || pinned("address=") || pinned("/place"));
   let osm = (lower.contains("openstreetmap.org/") || lower.contains("osm.org/"))
      && ["mlat=", "#map=", "/node/", "/way/"]
         .into_iter()
         .any(pinned);
   let others = lower.contains("bing.com/maps") && (pinned("cp=") || pinned("where1="))
      || lower.contains("waze.com/ul") && pinned("ll=")
      || lower.contains("here.com/") && pinned("map=")
      || lower.contains("yandex.") && lower.contains("/maps") && (pinned("ll=") || pinned("pt="));
   google || apple || osm || others
}

fn has_three_words(text: &str) -> bool {
   let lower = text.to_lowercase();
   if lower.contains("w3w.co/") || lower.contains("what3words.com/") {
      return true;
   }
   lower.match_indices("///").any(|(at, _)| {
      let rest = &lower[at + 3..];
      let token = rest
         .split(|letter: char| letter.is_whitespace() || letter == ',' || letter == ')')
         .next()
         .unwrap_or_default();
      let token = token.trim_end_matches(['.', '!', '?']);
      let parts = token.split('.').collect::<Vec<_>>();
      parts.len() == 3
         && parts
            .iter()
            .all(|part| part.chars().count() >= 2 && part.chars().all(char::is_alphabetic))
   })
}

fn scan(text: &str, options: &Options) -> Vec<Found> {
   let lower = text.to_lowercase();
   let mut found = Vec::new();
   if options.coordinates && has_coordinates(text) {
      found.push(Found::Coordinates);
   }
   if options.maps && has_map_link(&lower) {
      found.push(Found::MapLink);
   }
   if options.words && has_three_words(text) {
      found.push(Found::ThreeWords);
   }
   found
}

fn listing(found: &[Found]) -> String {
   let words = found.iter().map(|kind| kind.words()).collect::<Vec<_>>();
   match words.as_slice() {
      [] => String::new(),
      [one] => (*one).to_owned(),
      [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
   }
}

fn confirmed(text: &str, channel: Option<u64>) -> bool {
   HELD.with_borrow_mut(|held| {
      let again = held.as_ref().is_some_and(|held| {
         held.text == text
            && held.channel == channel
            && app::clock().saturating_sub(held.at) < CONFIRM_MS
      });
      if again {
         *held = None;
      }
      again
   })
}

struct LocationGuard;

#[velacord_sdk::plugin(
   options: Options,
   description: "Holds back a message for a second look when it gives away an exact place, like GPS coordinates, a map pin link or a what3words address",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for LocationGuard {
   async fn start() -> Result<(), String> {
      HOOK.set(Some(typing::follow(0u32, Moment::Send)?));
      Ok(())
   }

   fn before_send(_tag: u32, text: String, place: Spot) -> Verdict {
      let options = Options::load();
      if place.guild.is_none() && !options.dms {
         return Verdict::Keep;
      }
      if confirmed(&text, place.channel) {
         return Verdict::Keep;
      }
      let found = scan(&text, &options);
      if found.is_empty() {
         return Verdict::Keep;
      }
      HELD.set(Some(Held {
         text:    text.clone(),
         channel: place.channel,
         at:      app::clock(),
      }));
      RESTORING.set(Some(text));
      app::later(RESTORE, 0);
      screen::toast(&format!(
         "Not sent yet: this shows {}. Press Enter again to send it anyway",
         listing(&found)
      ));
      Verdict::Drop
   }

   async fn later(tag: u32, _id: u64) {
      if tag != RESTORE {
         return;
      }
      app::sleep(RESTORE_DELAY_MS).await;
      let Some(text) = RESTORING.take() else {
         return;
      };
      if let Err(err) = screen::write(&text) {
         app::warn(&format!(
            "location-guard: putting the text back: {}",
            err.name()
         ));
         screen::toast("Your message was held back. Type it again to send it anyway");
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn spots_places() {
      assert!(has_coordinates("meet at 52.52003, 13.40495 tomorrow"));
      assert!(has_coordinates("-33.8688,151.2093"));
      assert!(!has_coordinates("version 1.2, 3.4"));
      assert!(!has_coordinates("v12.3456, 7.8901"));
      assert!(has_map_link("https://www.google.com/maps/@52.5,13.4,15z"));
      assert!(has_map_link("https://maps.app.goo.gl/abc"));
      assert!(!has_map_link("https://www.google.com/search?q=maps"));
      assert!(has_three_words("it is ///filled.count.soap ok"));
      assert!(!has_three_words("see https://a.b/c///x"));
   }
}
