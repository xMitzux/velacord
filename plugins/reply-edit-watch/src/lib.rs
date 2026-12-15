use std::cell::RefCell;

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   storage,
   ui::{
      PictureShape,
      notify,
      notify_picture,
   },
};
use velacord_sdk::Event;

const WATCH_KEY: &str = "watched";
const WATCH_LIMIT: usize = 300;
const KEEP_MS: u64 = 3 * 86_400_000;
const SNIPPET_CHARS: usize = 80;
const SAVE_DELAY_MS: u32 = 5_000;
const CREATED: u32 = 1;
const UPDATED: u32 = 2;
const SAVE: u32 = 3;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "smallFixes",
      title = "Ignore small fixes",
      description = "Stay quiet when only a few letters changed, like a fixed typo, and no link was added",
      default = true
   )]
   small_fixes: bool,
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Watched {
   message: String,
   channel: String,
   author:  String,
   name:    String,
   avatar:  Option<String>,
   text:    String,
   at:      u64,
}

#[derive(Default)]
struct State {
   small_fixes: Option<bool>,
   watched:     Vec<Watched>,
   saving:      bool,
   hooks:       Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn text_of(value: Option<Value>) -> Option<String> {
   value.and_then(|value| value.text()).filter(|text| !text.is_empty())
}

fn id_of(value: Option<Value>) -> Option<u64> {
   value.and_then(|value| value.unsigned())
}

fn load() -> Vec<Watched> {
   storage::get(WATCH_KEY)
      .and_then(|text| Vec::<Watched>::parse(&text))
      .unwrap_or_default()
}

fn save_soon() {
   let start = STATE.with_borrow_mut(|state| !std::mem::replace(&mut state.saving, true));
   if start {
      defer(SAVE, 0);
   }
}

fn save_now() {
   let json = STATE.with_borrow_mut(|state| {
      state.saving = false;
      state.watched.to_json()
   });
   if let Err(err) = storage::set(WATCH_KEY, &json) {
      write(Level::Warn, &format!("reply-edit-watch: saving: {err:?}"));
   }
}

fn snippet(text: &str) -> String {
   let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= SNIPPET_CHARS {
      return flat;
   }
   format!("{}…", flat.chars().take(SNIPPET_CHARS).collect::<String>().trim_end())
}

fn links(text: &str) -> Vec<String> {
   text
      .split_whitespace()
      .map(|word| word.trim_matches(|letter: char| "<>()[]".contains(letter)))
      .filter(|word| {
         let lower = word.to_ascii_lowercase();
         lower.starts_with("http://") || lower.starts_with("https://") || lower.contains("discord.gg/")
      })
      .map(str::to_owned)
      .collect()
}

fn letters_changed(before: &str, after: &str) -> usize {
   let old = before.chars().collect::<Vec<_>>();
   let new = after.chars().collect::<Vec<_>>();
   if old.len().abs_diff(new.len()) > 8 || old.len() > 2_000 || new.len() > 2_000 {
      return usize::MAX;
   }
   let mut row = (0..=new.len()).collect::<Vec<_>>();
   for (i, left) in old.iter().enumerate() {
      let mut diagonal = row[0];
      row[0] = i + 1;
      for (j, right) in new.iter().enumerate() {
         let above = row[j + 1];
         row[j + 1] = if left == right {
            diagonal
         } else {
            1 + diagonal.min(above).min(row[j])
         };
         diagonal = above;
      }
   }
   row[new.len()]
}

fn worth_telling(before: &str, after: &str, ignore_small: bool) -> bool {
   let squash = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
   let (before, after) = (squash(before), squash(after));
   if before == after {
      return false;
   }
   if !ignore_small {
      return true;
   }
   let old_links = links(&before);
   if links(&after).iter().any(|link| !old_links.contains(link)) {
      return true;
   }
   letters_changed(&before, &after) > 3
}

fn on_created(json: &Value) {
   let Some(me) = current_user() else {
      return;
   };
   if id_of(json.get("author").and_then(|author| author.get("id"))) != Some(me) {
      return;
   }
   let Some(original) = json.get("referenced_message") else {
      return;
   };
   let Some(author) = original.get("author") else {
      return;
   };
   let Some(person) = id_of(author.get("id")) else {
      return;
   };
   if person == me {
      return;
   }
   let (Some(message), Some(channel), Some(text)) = (
      id_of(original.get("id")),
      id_of(original.get("channel_id")).or_else(|| id_of(json.get("channel_id"))),
      text_of(original.get("content")),
   ) else {
      return;
   };
   let entry = Watched {
      message: message.to_string(),
      channel: channel.to_string(),
      author:  person.to_string(),
      name:    text_of(author.get("global_name"))
         .or_else(|| text_of(author.get("username")))
         .unwrap_or_else(|| "Someone".to_owned()),
      avatar:  text_of(author.get("avatar"))
         .map(|hash| format!("https://cdn.discordapp.com/avatars/{person}/{hash}.png?size=128")),
      text,
      at:      now(),
   };
   STATE.with_borrow_mut(|state| {
      let cutoff = now().saturating_sub(KEEP_MS);
      state.watched.retain(|known| known.at >= cutoff && known.message != entry.message);
      state.watched.push(entry);
      if state.watched.len() > WATCH_LIMIT {
         let extra = state.watched.len() - WATCH_LIMIT;
         state.watched.drain(..extra);
      }
   });
   save_soon();
}

fn on_updated(json: &Value) {
   let Some(message) = id_of(json.get("id")) else {
      return;
   };
   let Some(after) = json.get("content").and_then(|content| content.text()) else {
      return;
   };
   let key = message.to_string();
   let found = STATE.with_borrow_mut(|state| {
      let ignore_small = *state.small_fixes.get_or_insert_with(|| Options::load().small_fixes);
      let entry = state.watched.iter_mut().find(|entry| entry.message == key)?;
      if !worth_telling(&entry.text, &after, ignore_small) {
         return None;
      }
      let before = std::mem::replace(&mut entry.text, after.clone());
      Some((entry.clone(), before))
   });
   let Some((entry, before)) = found else {
      return;
   };
   save_soon();
   let title = format!("{} changed a message you replied to", entry.name);
   let now_text = if after.trim().is_empty() {
      "now it's empty".to_owned()
   } else {
      format!("now: “{}”", snippet(&after))
   };
   let body = format!("Before: “{}”, {now_text}", snippet(&before));
   match entry.avatar {
      Some(url) => notify_picture(&title, Some(&body), false, &url, PictureShape::Circle),
      None => notify(&title, Some(&body), false),
   }
}

struct ReplyEditWatch;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   description: "Tells you when someone changes a message after you replied to it, while Discord is open and for 3 days after your reply",
   version: "1.0.2",
   author: "Velacord",
   warning: "Saves the text and sender of up to 300 messages you replied to, for 3 days, on this PC, so it can notice edits",
   enabled: false,
)]
impl Plugin for ReplyEditWatch {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         subscribe(CREATED, Event::MessageCreate.name(), all)?,
         subscribe(UPDATED, Event::MessageUpdate.name(), all)?,
      ];
      let watched = load();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.watched = watched;
      });
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      let json = payload.json();
      match tag {
         CREATED => on_created(&json),
         UPDATED => on_updated(&json),
         _ => {},
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == SAVE {
         sleep(SAVE_DELAY_MS).await;
         save_now();
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.small_fixes = Some(options.small_fixes));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn small_fixes_stay_quiet() {
      assert!(!worth_telling("see you at 8", "see you at 8 ", true));
      assert!(!worth_telling("teh plan is fine", "the plan is fine", true));
      assert!(worth_telling("yes I agree", "no I don't agree at all", true));
      assert!(worth_telling("check this", "check this https://evil.example", true));
      assert!(worth_telling("teh plan", "the plan", false));
   }
}
