use crate::{
   Badge,
   art,
};

const DISCORD: &str = "discord";
const ANYONE: &str = "badgevault";

const OTHER_ART: [(&str, &str); 1] = [(
   "vencord:vencord contributor",
   "https://cdn.discordapp.com/emojis/1562267648857997356.webp?size=128",
)];

#[derive(velacord_sdk::FromJson)]
pub struct Entry {
   #[json(name = "mod")]
   origin:  Option<String>,
   #[json(name = "badge")]
   picture: Option<String>,
   #[json(name = "tooltip")]
   name:    Option<String>,
}

fn filled(text: Option<&String>) -> Option<&str> {
   text.map(|text| text.trim()).filter(|text| !text.is_empty())
}

impl Entry {
   fn badge(&self, anyones: bool) -> Option<Badge> {
      let origin = filled(self.origin.as_ref())?.to_lowercase();
      if origin == DISCORD || (origin == ANYONE && !anyones) {
         return None;
      }
      let name = filled(self.name.as_ref())?;
      let key = format!("{origin}:{}", name.to_lowercase());
      let picture = OTHER_ART
         .iter()
         .find_map(|(badge, picture)| (*badge == key).then_some(*picture))
         .or_else(|| filled(self.picture.as_ref()))
         .filter(|picture| art::allowed(picture))?;
      Some(Badge {
         uri:   picture.to_owned(),
         name:  name.to_owned(),
         ours:  false,
         about: None,
      })
   }
}

pub fn badges(entries: &[Entry], anyones: bool) -> Vec<Badge> {
   let mut badges: Vec<Badge> = Vec::new();
   for badge in entries.iter().filter_map(|entry| entry.badge(anyones)) {
      if badges.iter().all(|earlier| earlier.uri != badge.uri) {
         badges.push(badge);
      }
   }
   badges
}

#[cfg(test)]
mod tests {
   use super::{
      Entry,
      OTHER_ART,
      badges,
   };

   const ART: &str = "https://badges.vencord.dev/a.png";

   fn entry(origin: &str, picture: &str, name: &str) -> Entry {
      let text = |text: &str| (text != "-").then(|| text.to_owned());
      Entry {
         origin:  text(origin),
         picture: text(picture),
         name:    text(name),
      }
   }

   fn names(entries: &[Entry], anyones: bool) -> Vec<String> {
      badges(entries, anyones)
         .into_iter()
         .map(|badge| badge.name)
         .collect()
   }

   #[test]
   fn entries_without_origin_name_or_known_picture_are_skipped() {
      let entries = [
         entry("-", ART, "a"),
         entry("  ", ART, "b"),
         entry("x", ART, "-"),
         entry("x", ART, "  "),
         entry("x", "-", "c"),
         entry("x", "https://example.com/a.png", "d"),
         entry(" Discord ", ART, "e"),
         entry(" X ", " https://badges.vencord.dev/a.png ", " f "),
      ];
      assert_eq!(names(&entries, true), ["f"]);
      assert_eq!(badges(&entries, true)[0].uri, ART);
   }

   #[test]
   fn badges_anyone_can_make_are_a_choice() {
      let entries = [entry("BadgeVault", ART, "mine")];
      assert!(names(&entries, false).is_empty());
      assert_eq!(names(&entries, true), ["mine"]);
   }

   #[test]
   fn the_same_picture_shows_once() {
      let other = "https://badges.vencord.dev/b.png";
      let entries = [
         entry("x", ART, "a"),
         entry("y", other, "b"),
         entry("z", ART, "c"),
      ];
      assert_eq!(names(&entries, false), ["a", "b"]);
   }

   #[test]
   fn a_replaced_picture_wins_even_over_none() {
      let shown = badges(&[entry("Vencord", "-", "Vencord Contributor")], false);
      assert_eq!(shown[0].uri, OTHER_ART[0].1);
      assert_eq!(shown[0].name, "Vencord Contributor");
   }
}
