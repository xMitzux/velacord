use velacord_sdk::MEDIA_HIDDEN;

use crate::{
   velacord::plugin::json::{
      Kind,
      Value,
   },
   versions::written_at,
};

const EXTRA_WEIGHT: [&str; 15] = [
   "member",
   "reactions",
   "interaction",
   "interaction_metadata",
   "components",
   "resolved",
   "thread",
   "application",
   "activity",
   "call",
   "avatar_decoration_data",
   "collectibles",
   "clan",
   "primary_guild",
   "display_name_styles",
];
pub const FILES: &str = "attachments";
const MEDIA: [&str; 2] = [FILES, "embeds"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct About {
   pub id:     Option<u64>,
   pub author: u64,
   pub bot:    bool,
}

fn describe(copy: &Value) -> Option<About> {
   copy.get("timestamp").and_then(|time| time.text())?;
   let author = copy.get("author")?;
   Some(About {
      id:     copy.get("id").and_then(|id| id.unsigned()),
      author: author.get("id").and_then(|id| id.unsigned())?,
      bot:    author.get("bot").and_then(|bot| bot.boolean()).unwrap_or(false),
   })
}

pub fn about(copy: &str) -> Option<About> {
   describe(&Value::parse(copy)?)
}

pub fn hides_media(message: &Value) -> bool {
   message.get(MEDIA_HIDDEN).is_some()
}

pub fn of(message: &Value, before: Option<&str>) -> Option<String> {
   let hidden = hides_media(message);
   let copy = match before.and_then(Value::parse) {
      Some(copy) => {
         for (key, value) in message.entries() {
            if !(hidden && (key == MEDIA_HIDDEN || MEDIA.contains(&key.as_str()))) {
               copy.set(&key, &value.to_text());
            }
         }
         copy
      },
      None => {
         let copy = Value::parse(&message.to_text())?;
         if hidden {
            copy.remove(MEDIA_HIDDEN);
            for key in MEDIA {
               copy.set(key, "[]");
            }
         }
         copy
      },
   };
   copy.remove_deep(&EXTRA_WEIGHT.map(str::to_owned), None);
   describe(&copy)?;
   Some(copy.to_text())
}

pub fn is_newer(id: u64, fresh: &str, known: &str) -> bool {
   written_at(id, fresh) > written_at(id, known)
}

pub fn files_in(copy: &str, wanted: &[u64]) -> Vec<Value> {
   Value::parse(copy)
      .and_then(|copy| copy.get(FILES))
      .map(|files| files.items())
      .unwrap_or_default()
      .into_iter()
      .filter(|file| {
         file
            .get("id")
            .and_then(|id| id.unsigned())
            .is_some_and(|id| wanted.contains(&id))
      })
      .collect()
}

pub fn add_files(message: &Value, files: &[Value]) -> bool {
   let there = message
      .get(FILES)
      .filter(|there| there.kind() == Kind::Array)
      .map(|there| there.items())
      .unwrap_or_default();
   let all = there.iter().chain(files).map(Value::to_text).collect::<Vec<_>>();
   message.set(FILES, &format!("[{}]", all.join(",")))
}
