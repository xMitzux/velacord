use velacord_sdk::ToJson as _;

use crate::{
   Badge,
   art,
};

const RARITY: u32 = 5;

#[derive(velacord_sdk::ToJson)]
struct OnProfile {
   id:              String,
   description:     String,
   icon:            String,
   simple_icon_url: String,
}

#[derive(velacord_sdk::ToJson)]
struct InDirectory {
   badge_id:                  u64,
   rarity:                    u32,
   description:               String,
   name:                      String,
   complex_icon_static_url:   String,
   simple_icon_raster_url:    String,
   simple_icon_url:           String,
   #[json(leave_out)]
   complex_icon_animated_url: Option<String>,
   #[json(leave_out)]
   info_label:                Option<String>,
   is_earnable:               bool,
   owned:                     bool,
   hidden:                    bool,
}

pub fn for_profile(badges: &[Badge]) -> String {
   badges
      .iter()
      .map(|badge| {
         OnProfile {
            id:              art::number(&badge.uri).to_string(),
            description:     badge.shown_name(),
            icon:            art::packed(&badge.uri),
            simple_icon_url: badge.uri.clone(),
         }
      })
      .collect::<Vec<_>>()
      .to_json()
}

pub fn for_directory(badges: &[Badge], name_source: bool) -> String {
   badges
      .iter()
      .map(|badge| {
         let picture = art::still_address(&badge.uri);
         let source = name_source.then(|| badge.label());
         let origin = source.map(|source| format!("{source} badge."));
         InDirectory {
            badge_id:                  art::number(&badge.uri),
            name:                      badge.shown_name(),
            description:               badge.about.clone().or(origin).unwrap_or_default(),
            rarity:                    RARITY,
            simple_icon_url:           picture.clone(),
            simple_icon_raster_url:    picture.clone(),
            complex_icon_static_url:   picture,
            complex_icon_animated_url: art::moving_address(&badge.uri),
            info_label:                source.map(str::to_owned),
            is_earnable:               true,
            owned:                     true,
            hidden:                    false,
         }
      })
      .collect::<Vec<_>>()
      .to_json()
}

pub fn in_front(ours: &str, theirs: &str) -> String {
   let inside = |list: &str| -> Option<String> {
      let inside = list.trim().strip_prefix('[')?.strip_suffix(']')?.trim();
      (!inside.is_empty()).then(|| inside.to_owned())
   };
   let all = [ours, theirs]
      .into_iter()
      .filter_map(inside)
      .collect::<Vec<_>>();
   format!("[{}]", all.join(","))
}

#[cfg(test)]
mod tests {
   use super::{
      for_directory,
      for_profile,
      in_front,
   };
   use crate::Badge;

   fn badge(ours: bool, name: &str, about: Option<&str>, uri: &str) -> Badge {
      Badge {
         uri: uri.to_owned(),
         name: name.to_owned(),
         ours,
         about: about.map(str::to_owned),
      }
   }

   #[test]
   fn ours_stand_before_theirs() {
      assert_eq!(in_front("[1,2]", "[3,[4]]"), "[1,2,3,[4]]");
      assert_eq!(in_front("[1]", " [ ] "), "[1]");
      assert_eq!(in_front("[1]", ""), "[1]");
   }

   #[test]
   fn a_profile_gets_the_packed_picture() {
      let json = for_profile(&[badge(true, "Developer", None, "a")]);
      assert!(
         json.contains(r#""description":"Velacord Developer""#),
         "{json}"
      );
      assert!(json.contains(r#""icon":"phx_u_61""#), "{json}");
      assert!(json.contains(r#""simple_icon_url":"a""#), "{json}");
      assert!(json.contains(r#""id":""#), "{json}");
   }

   #[test]
   fn the_directory_says_where_a_badge_comes_from() {
      let badges = [badge(false, "Contributor", None, "a.gif")];
      let named = for_directory(&badges, true);
      assert!(
         named.contains(r#""description":"Community badge.""#),
         "{named}"
      );
      assert!(named.contains(r#""info_label":"Community""#), "{named}");
      assert!(
         named.contains(r#""complex_icon_animated_url":"https://"#),
         "{named}"
      );
      let bare = for_directory(&badges, false);
      assert!(bare.contains(r#""description":"""#), "{bare}");
      assert!(!bare.contains("info_label"), "{bare}");
   }

   #[test]
   fn a_velacord_badge_brings_its_own_words() {
      let owner = [badge(true, "Velacord Owner", Some("Runs it."), "a.png")];
      for named in [true, false] {
         let json = for_directory(&owner, named);
         assert!(json.contains(r#""description":"Runs it.""#), "{json}");
         assert!(!json.contains("complex_icon_animated_url"), "{json}");
      }
      let plain = for_directory(&[badge(true, "Owner", None, "a")], true);
      assert!(
         plain.contains(r#""description":"Velacord badge.""#),
         "{plain}"
      );
   }
}
