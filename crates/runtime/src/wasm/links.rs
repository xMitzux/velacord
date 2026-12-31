use std::sync::{
   LazyLock,
   Mutex,
};

use serde_json::Value as Json;

use super::{
   lock,
   seen::UrlsSeen,
};
use crate::permissions::{
   LinkHost,
   Links,
   Permissions,
};

const DEEPEST: usize = 127;

static FROM_DISCORD: LazyLock<Mutex<UrlsSeen>> = LazyLock::new(Mutex::default);

pub(super) fn came_from_discord(url: &str) -> bool {
   lock(&FROM_DISCORD).contains(url)
}

pub(crate) fn remember(links: &Links) {
   let mut known = lock(&FROM_DISCORD);
   let everyone = Permissions::default();
   everyone
      .out_of_reach(links)
      .for_each(|url| known.insert(url));
}

#[derive(Default)]
pub(crate) struct Vouched {
   links: Option<Links>,
}

impl Vouched {
   pub(crate) fn stranger(
      &mut self,
      permissions: &Permissions,
      before: impl FnOnce() -> Links,
      after: &str,
   ) -> Option<LinkHost> {
      if permissions.reaches_everything() {
         self.links = None;
         return None;
      }
      let after = Links::scan(after);
      let before = self.links.get_or_insert_with(before);
      let stranger = permissions.added(before, &after, came_from_discord);
      if stranger.is_none() {
         *before = after;
      }
      stranger
   }
}

fn nests_within(json: &Json, levels: usize) -> bool {
   let deeper = |json: &Json| nests_within(json, levels - 1);
   match json {
      Json::Array(items) => levels > 0 && items.iter().all(deeper),
      Json::Object(fields) => levels > 0 && fields.values().all(deeper),
      _ => true,
   }
}

pub(crate) fn text_discord_can_read(json: &Json) -> Option<String> {
   nests_within(json, DEEPEST).then(|| json.to_string())
}

#[cfg(test)]
mod tests {

   use super::*;

   fn stranger(before: &str, after: &str) -> bool {
      let nothing = Permissions::default();
      Vouched::default()
         .stranger(&nothing, || Links::inside_payload(before), after)
         .is_some()
   }

   #[test]
   fn a_link_that_was_there_before_may_stay() {
      let before = r#"{"a":["https://one.example/x"],"b":{"c":"https://two.example"}}"#;
      assert!(!stranger(before, r#"{"b":"https://two.example"}"#));
      assert!(!stranger(before, r#"{"a":"nothing"}"#));
      assert!(stranger(before, r#"{"a":"https://three.example"}"#));
   }

   #[test]
   fn a_value_that_is_overwritten_in_the_same_text_does_not_count() {
      let before = r#"{"a":{"b":"https://hidden.example","b":["https://real.example"]}}"#;
      assert!(stranger(before, r#""https://hidden.example""#));
      assert!(!stranger(before, r#""https://real.example""#));
   }

   #[test]
   fn a_page_discord_sent_is_known_but_not_its_neighbours() {
      let after = r#"["https://sent.example/page"]"#;
      assert!(stranger("[]", after));
      remember(&Links::scan(after));
      assert!(!stranger("[]", after));
      assert!(stranger("[]", r#"["https://sent.example/else"]"#));
   }

   #[test]
   fn an_accepted_change_is_the_next_starting_point() {
      let nothing = Permissions::default();
      let mut vouched = Vouched::default();
      let start = || Links::scan(r#"["https://a.example","https://b.example"]"#);
      assert!(
         vouched
            .stranger(&nothing, start, r#"["https://a.example"]"#)
            .is_none()
      );
      assert!(
         vouched
            .stranger(&nothing, start, r#"["https://b.example"]"#)
            .is_some()
      );
   }

   #[test]
   fn text_is_only_written_as_deep_as_it_can_be_read_again() {
      let nested =
         |levels: usize| (0..levels).fold(Json::Null, |inner, _| Json::Array(vec![inner]));
      for levels in [0, 1, 126, 127] {
         let text = text_discord_can_read(&nested(levels)).unwrap();
         assert_eq!(serde_json::from_str::<Json>(&text).unwrap(), nested(levels));
      }
      assert!(text_discord_can_read(&nested(128)).is_none());
      assert!(serde_json::from_str::<Json>(&nested(128).to_string()).is_err());
   }

   #[test]
   fn numbers_and_odd_letters_survive() {
      let json = serde_json::json!({
         "ids": [u64::MAX, i64::MIN, 0.1, 1e300],
         "text": "\u{0}\u{1f}\"\\\u{2028}\u{1f600}",
      });
      let text = text_discord_can_read(&json).unwrap();
      assert_eq!(serde_json::from_str::<Json>(&text).unwrap(), json);
   }
}
