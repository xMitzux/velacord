use std::collections::BTreeSet;

use serde_json::Value;

const SHAPES: &[(&str, &str)] = &[
   (
      "list_guilds",
      r#"[{ "id": "id", "name": "", "unread": true, "mentions": 0 }]"#,
   ),
   (
      "list_unread_channels",
      r#"[{ "channel_id": "id", "guild_id?": "id", "mentions": 0 }]"#,
   ),
   (
      "guild_mute_settings",
      r#"{ "state": { "muted": true, "expired": true } }"#,
   ),
   ("get_settings", r#"{ "show_current_game": true }"#),
   ("get_locale", r#"{ "locale": "" }"#),
   (
      "list_relationships",
      r#"[{ "user_id": "id", "name": "", "status": "" }]"#,
   ),
   ("MESSAGE_CREATE", MESSAGE),
   ("MESSAGE_UPDATE", MESSAGE),
   (
      "MESSAGE_DELETE",
      r#"{ "id": "id", "channel_id": "id", "guild_id?": "id" }"#,
   ),
   ("TYPING_START", r#"{ "user_id": "id", "channel_id": "id" }"#),
   (
      "USER_SETTINGS_PROTO_UPDATE",
      r#"{ "partial": true, "settings": { "type": 1, "proto": "text" } }"#,
   ),
   (
      "VOICE_STATE_UPDATE",
      r#"{
         "user_id": "id", "channel_id?": "id", "guild_id?": "id", "session_id": "",
         "self_mute": true, "self_stream": true
      }"#,
   ),
   (
      "GUILD_CREATE",
      r#"{ "id": "id", "joined_at": "", "owner_id": "id" }"#,
   ),
   (
      "CHANNEL_CREATE",
      r#"{
         "id": "id", "type?": 0, "nsfw?": true, "name?": "", "owner_id?": "id",
         "recipients?": [{ "id": "id", "username": "" }]
      }"#,
   ),
   (
      "READY",
      r#"{
         "session_id": "",
         "user_settings_proto?": "text",
         "user": { "id": "id", "username?": "", "email?": "", "phone?": "", "mfa_enabled?": true, "flags?": 0 },
         "relationships?": [{ "id": "id", "type": 0, "nickname?": "" }],
         "sessions?": [{ "session_id": "", "status": "", "activities?": [{ "type": 0, "name": "", "details?": "", "state?": "" }] }]
      }"#,
   ),
   (
      "PRESENCE_UPDATE",
      r#"{ "user": { "id": "id" }, "status": "", "activities": [{ "type": 0, "name": "", "details?": "", "state?": "" }] }"#,
   ),
   (
      "READY_SUPPLEMENTAL",
      r#"{
         "merged_presences": {
            "friends": [{ "user_id": "id", "status": "", "activities": [{ "type": 0, "name": "", "details?": "", "state?": "" }] }],
            "guilds": []
         },
         "guilds": []
      }"#,
   ),
   (
      "USER_UPDATE",
      r#"{ "id": "id", "username?": "", "email?": "", "mfa_enabled?": true, "flags?": 0 }"#,
   ),
   (
      "RELATIONSHIP_ADD",
      r#"{
         "id": "id", "type": 0, "user_ignored?": true,
         "user?": { "id": "id", "username": "", "avatar?": "" }
      }"#,
   ),
   (
      "RELATIONSHIP_REMOVE",
      r#"{ "id": "id", "type": 0, "user_ignored": true }"#,
   ),
   ("presence", r#"[{ "type": 0, "name": "" }]"#),
   (
      "POST /channels/*/messages",
      r#"{
         "content": "", "flags": 0, "attachments": [{ "filename": "" }],
         "message_reference?": { "message_id": "id" }, "allowed_mentions?": { "replied_user": true }
      }"#,
   ),
   (
      "POST /channels/*/attachments",
      r#"{ "files": [{ "filename": "" }] }"#,
   ),
   ("POST /channels/*/messages/*/ack", "{}"),
   ("POST /read-states/ack-bulk", "{}"),
   (
      "GET /channels/*/messages",
      r#"[{ "id": "id", "content": "", "author": { "id": "id", "username": "" } }]"#,
   ),
   ("GET /users/@me/guilds", r#"[{ "id": "id" }]"#),
   (
      "GET /guilds/*/channels",
      r#"[{ "id": "id", "last_message_id?": "id" }]"#,
   ),
   ("GET /streams/*/preview", r#"{ "url": "" }"#),
   (
      "GET /users/*/badges",
      r#"{ "badges": [{ "name": "", "description": "" }] }"#,
   ),
   (
      "GET /users/*/profile",
      r#"{
         "user?": { "id": "id", "username?": "" }, "user_profile?": { "bio": "" },
         "badges?": [{ "description": "" }],
         "mutual_guilds?": [{ "id": "id" }], "mutual_friends_count?": 0
      }"#,
   ),
   (
      "GET /quests/@me",
      r#"{
         "quests": [{
            "id": "id",
            "config": {
               "expires_at?": "",
               "messages": { "quest_name": "" },
               "rewards_config": { "rewards": [{ "messages": { "name": "" } }] },
               "task_config_v2?": { "tasks": { "*": { "target": 0 } } }
            },
            "user_status": {
               "enrolled_at?": "", "completed_at?": "", "claimed_at?": "",
               "progress?": { "*": { "value": 0 } }
            }
         }]
      }"#,
   ),
   (
      "POST /quests/*/video-progress",
      r#"{ "completed_at?": "", "progress?": { "*": { "value": 0 } } }"#,
   ),
   (
      "POST /quests/*/heartbeat",
      r#"{ "completed_at?": "", "progress?": { "*": { "value": 0 } } }"#,
   ),
   ("POST /quests/*/enroll", r#"{ "enrolled_at": "" }"#),
   ("GET /users/@me/channels", r#"[{ "id": "id" }]"#),
   ("https://discord.com/api/v9/gateway", r#"{ "url": "" }"#),
   (
      "https://discordstatus.com/api/v2/summary.json",
      r#"{ "incidents": [{ "name": "", "impact": "" }] }"#,
   ),
   (
      "https://sponsor.ajay.app/api/branding",
      r#"{
         "titles": [{ "title": "", "original": true, "votes": 0, "locked": true }],
         "thumbnails": [null]
      }"#,
   ),
   (
      "https://translate-pa.googleapis.com/v1/translate",
      r#"{ "translation": "", "sourceLanguage": "" }"#,
   ),
   (
      "https://translate-pa.googleapis.com/v1/supportedLanguages",
      r#"{ "sourceLanguages": [{ "language": "", "name": "" }] }"#,
   ),
   (
      "https://badges.equicord.org/users",
      r#"{ "users": { "*": [{ "mod": "", "badge": "", "tooltip": "" }] } }"#,
   ),
   (
      "https://velacord.dev/badges.json",
      r#"{
         "version": 0, "users": { "*": [""] },
         "badges": { "*": { "label": "", "description": "", "icon": "" } }
      }"#,
   ),
];

const MESSAGE: &str = r#"{
   "id": "id", "channel_id": "id", "guild_id?": "id", "nonce?": "id", "type?": 0, "flags?": 0,
   "content": "",
   "author": { "id": "id", "username": "", "bot?": true, "avatar_decoration_data?": { "asset": "" } },
   "embeds?": [{ "url": "", "title?": "", "type?": "", "thumbnail?": { "url": "" } }],
   "attachments?": [{ "id": "id", "filename": "", "url": "", "content_type": "", "flags?": 0 }],
   "channel_type?": 0,
   "mentions?": [{ "id": "id", "username": "" }],
   "message_reference?": { "message_id": "id" },
   "referenced_message?": { "id": "id", "author": { "id": "id", "username": "" } }
}"#;

pub fn same_place(pattern: &str, place: &str) -> bool {
   let place = if pattern.contains('?') {
      place
   } else {
      place.split('?').next().unwrap_or_default()
   };
   let mut parts = place.split('/');
   pattern.split('/').all(|wanted| {
      parts
         .next()
         .is_some_and(|part| wanted == "*" || wanted == part)
   }) && parts.next().is_none()
}

pub fn of(what: &str) -> Option<Value> {
   let place = what.split('?').next().unwrap_or_default();
   let (_, shape) = SHAPES.iter().find(|(known, _)| same_place(known, place))?;
   serde_json::from_str(shape).ok()
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Fit {
   pub wrong:   Vec<String>,
   pub unknown: BTreeSet<String>,
}

fn below(path: &str, step: &str) -> String {
   let step = if step.bytes().all(|byte| byte.is_ascii_digit()) {
      "*"
   } else {
      step
   };
   if path.is_empty() {
      step.to_owned()
   } else {
      format!("{path}.{step}")
   }
}

impl Fit {
   pub fn of(shape: &Value, real: &Value) -> Self {
      let mut fit = Self::default();
      fit.compare("", shape, real);
      fit
   }

   fn compare(&mut self, path: &str, shape: &Value, real: &Value) {
      let (fits, wanted) = match shape {
         Value::Null => (true, "anything"),
         Value::Bool(_) => (real.is_boolean(), "true or false"),
         Value::Number(_) => (real.is_i64() || real.is_u64(), "a whole number"),
         Value::String(kind) if kind == "id" => {
            let id = real.as_str().and_then(|id| id.parse::<u64>().ok());
            (id.is_some(), "an ID in quotes")
         },
         Value::String(_) => (real.is_string(), "text"),
         Value::Array(_) => (real.is_array(), "a list"),
         Value::Object(_) => (real.is_object(), "an object"),
      };
      if !fits {
         let whole = if path.is_empty() { "it" } else { path };
         self.wrong.push(format!("{whole} is not {wanted}"));
         return;
      }
      if let (Value::Array(shape), Value::Array(real)) = (shape, real) {
         for (item, shape) in real.iter().zip(shape.iter().cycle()) {
            self.compare(&below(path, "*"), shape, item);
         }
      }
      if let (Value::Object(shape), Value::Object(real)) = (shape, real) {
         self.compare_fields(path, shape, real);
      }
   }

   fn compare_fields(
      &mut self,
      path: &str,
      shape: &serde_json::Map<String, Value>,
      real: &serde_json::Map<String, Value>,
   ) {
      if let Some(any) = shape.get("*") {
         for value in real.values() {
            self.compare(&below(path, "*"), any, value);
         }
         return;
      }
      for (name, inner) in shape {
         let required = name.trim_end_matches('?');
         match real.get(required) {
            None | Some(Value::Null) if name.ends_with('?') => {},
            None => {
               self
                  .wrong
                  .push(format!("{} is missing", below(path, required)));
            },
            Some(value) => self.compare(&below(path, required), inner, value),
         }
      }
      for name in real.keys().filter(|name| field(shape, name).is_none()) {
         self.unknown.insert(below(path, name));
      }
   }
}

fn field<'a>(shape: &'a serde_json::Map<String, Value>, name: &str) -> Option<&'a Value> {
   shape
      .get(name)
      .or_else(|| shape.get(&format!("{name}?")))
      .or_else(|| shape.get("*"))
}

fn knows(shape: &Value, pointer: &str) -> bool {
   let mut steps = pointer.split('/').skip(1);
   steps
      .try_fold(shape, |shape, step| {
         match shape {
            Value::Object(fields) => field(fields, step),
            Value::Array(items) => items.first(),
            _ => None,
         }
      })
      .is_some()
}

#[derive(Clone, Debug)]
pub struct Json {
   what:  String,
   shape: Value,
   value: Value,
}

impl Json {
   #[must_use]
   pub fn written(what: &str, value: Value) -> Self {
      let json = Self::read(what, value);
      let unknown = Fit::of(&json.shape, &json.value).unknown;
      assert!(
         unknown.is_empty(),
         "{what} doesn't know the field {unknown:?}"
      );
      json
   }

   #[must_use]
   pub fn read(what: &str, value: Value) -> Self {
      let shape = of(what).unwrap_or_else(|| panic!("shape.rs does not say how {what} looks"));
      let wrong = Fit::of(&shape, &value).wrong;
      assert!(
         wrong.is_empty(),
         "{what} has something else at {wrong:?}: {value}"
      );
      Self {
         what: what.to_owned(),
         shape,
         value,
      }
   }

   #[must_use]
   pub fn maybe(&self, pointer: &str) -> Option<&Value> {
      assert!(
         knows(&self.shape, pointer),
         "{} has no {pointer}",
         self.what
      );
      self.value.pointer(pointer).filter(|value| !value.is_null())
   }

   #[must_use]
   pub fn at(&self, pointer: &str) -> &Value {
      let found = self.maybe(pointer);
      found.unwrap_or_else(|| panic!("{} lacks {pointer}: {}", self.what, self.value))
   }

   #[must_use]
   pub fn each(&self, list: &str, field: &str) -> Vec<&Value> {
      assert!(
         knows(&self.shape, &format!("{list}/0/{field}")),
         "{} has no {list} with a {field}",
         self.what
      );
      let items = self.maybe(list).and_then(Value::as_array);
      items
         .into_iter()
         .flatten()
         .map(|item| item.get(field).unwrap_or(&Value::Null))
         .collect()
   }

   #[must_use]
   pub const fn whole(&self) -> &Value {
      &self.value
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   fn typing(value: Value) -> Fit {
      Fit::of(&of("TYPING_START").unwrap(), &value)
   }

   #[test]
   fn every_shape_is_json_and_known_once() {
      for (at, (name, shape)) in SHAPES.iter().enumerate() {
         assert!(serde_json::from_str::<Value>(shape).is_ok(), "{name}");
         assert!(
            SHAPES[at + 1..].iter().all(|(other, _)| other != name),
            "{name} twice"
         );
      }
   }

   #[test]
   fn a_renamed_field_is_both_missing_and_unknown() {
      let fit = typing(json!({ "user": "1", "channel_id": "2" }));
      assert_eq!(fit.wrong, ["user_id is missing"]);
      assert_eq!(fit.unknown, BTreeSet::from(["user".to_owned()]));
   }

   #[test]
   fn a_field_of_the_wrong_kind_is_named() {
      let fit = typing(json!({ "user_id": 1, "channel_id": "two" }));
      let mut wrong = fit.wrong;
      wrong.sort_unstable();
      assert_eq!(wrong, [
         "channel_id is not an ID in quotes",
         "user_id is not an ID in quotes"
      ]);
      assert_eq!(typing(json!([])).wrong, ["it is not an object"]);
   }

   #[test]
   fn paths_name_no_value_and_no_id() {
      let shape = json!({ "ok": of("list_guilds").unwrap() });
      let real = json!({ "ok": [{
         "id": "1", "name": "secret", "unread": 1, "mentions": 0, "icons": { "2": "secret" }, "77": "secret",
      }] });
      let fit = Fit::of(&shape, &real);
      assert_eq!(fit.wrong, ["ok.*.unread is not true or false"]);
      assert_eq!(
         fit.unknown,
         BTreeSet::from(["ok.*.*".to_owned(), "ok.*.icons".to_owned()])
      );
   }

   #[test]
   fn an_optional_field_may_be_missing_or_null_but_not_of_another_kind() {
      let shape = of("list_unread_channels").unwrap();
      let channel = |guild: Value| json!([{ "channel_id": "1", "mentions": 0, "guild_id": guild }]);
      assert_eq!(Fit::of(&shape, &channel(Value::Null)), Fit::default());
      assert_eq!(Fit::of(&shape, &channel(json!("5"))), Fit::default());
      assert_eq!(Fit::of(&shape, &channel(json!(5))).wrong, ["*.guild_id \
                                                              is not an ID \
                                                              in quotes"]);
      assert_eq!(
         Fit::of(&shape, &json!([{ "channel_id": "1", "mentions": 0 }])),
         Fit::default()
      );
   }

   #[test]
   fn a_place_matches_part_by_part() {
      assert!(same_place(
         "GET /users/*/profile",
         "GET /users/5/profile?with=1"
      ));
      assert!(!same_place("GET /users/*/profile", "GET /users/5"));
      assert!(!same_place("GET /users/*", "GET /users/5/profile"));
      assert!(!same_place("PUT /x/@me?type=1", "PUT /x/@me"));
      assert!(same_place("PUT /x/@me?type=1", "PUT /x/@me?type=1"));
   }

   #[test]
   #[should_panic(expected = "doesn't know the field")]
   fn a_field_too_many_stops_a_test() {
      drop(Json::written(
         "TYPING_START",
         json!({ "user_id": "1", "channel_id": "2", "extra": 1 }),
      ));
   }

   #[test]
   #[should_panic(expected = "channel_id is missing")]
   fn a_missing_field_stops_a_test() {
      drop(Json::written("TYPING_START", json!({ "user_id": "1" })));
   }

   #[test]
   #[should_panic(expected = "has no /user_idd")]
   fn reading_a_misspelled_field_stops_a_test() {
      let typing = Json::read("TYPING_START", json!({ "user_id": "1", "channel_id": "2" }));
      assert!(typing.maybe("/user_idd").is_none());
   }

   #[test]
   #[should_panic(expected = "does not say how")]
   fn an_unknown_event_stops_a_test() {
      drop(Json::written("TYPING_STARTED", json!({})));
   }
}
