use std::cell::RefCell;

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::current_user,
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   regex::{
      Pattern,
      PatternFlags,
   },
   rewrite::{
      intercept,
      set_raw_json,
   },
   ui::toast,
};
use velacord_sdk::{
   Api,
   Event,
};

const SPOILER_FLAG: u64 = 1 << 3;

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Cover {
   #[default]
   #[choice(value = "message", label = "The whole message")]
   Message,
   #[choice(value = "words", label = "Only the trigger words")]
   Words,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "flagged",
      title = "Trigger words",
      description = "Words or phrases, one per line or separated by commas. Upper and lower case don't matter",
      default = "",
      multiline
   )]
   words:       String,
   #[setting(
      key = "cover",
      title = "What to blur",
      description = "Blur the whole message or only the words that matched",
      default = Cover::Message
   )]
   cover:       Cover,
   #[setting(
      key = "blurMedia",
      title = "Also blur pictures and files",
      description = "Mark the attachments of a matching message as spoilers too",
      default = true
   )]
   blur_media:  bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Updated,
   MessagesGet,
}

#[derive(Default)]
struct State {
   pattern:      Option<Pattern>,
   hooks:        Vec<Subscription>,
   interceptors: Vec<Interceptor>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn escape(word: &str) -> String {
   let mut out = String::with_capacity(word.len() * 2);
   for letter in word.chars() {
      if "\\^$.|?*+()[]{}/-".contains(letter) {
         out.push('\\');
      }
      out.push(letter);
   }
   out
}

fn words_in(text: &str) -> Vec<String> {
   text
      .split(|letter: char| letter == ',' || letter == '\n')
      .map(str::trim)
      .filter(|word| !word.is_empty())
      .map(str::to_owned)
      .collect()
}

fn build(options: &Options) -> Option<Pattern> {
   let words = words_in(&options.words);
   if words.is_empty() {
      return None;
   }
   let source = words.iter().map(|word| escape(word)).collect::<Vec<_>>().join("|");
   match Pattern::parse(
      &source,
      PatternFlags::GLOBAL | PatternFlags::IGNORE_CASE | PatternFlags::UNICODE,
   ) {
      Ok(pattern) => Some(pattern),
      Err(err) => {
         write(Level::Warn, &format!("trigger words don't form a pattern: {err}"));
         toast("Content Warning couldn't read one of your trigger words");
         None
      },
   }
}

fn reload() {
   let pattern = build(&Options::load());
   STATE.with_borrow_mut(|state| state.pattern = pattern);
}

fn spans(content: &str) -> Vec<(usize, usize)> {
   STATE.with_borrow(|state| {
      let Some(pattern) = state.pattern.as_ref() else {
         return Vec::new();
      };
      pattern
         .find(content)
         .into_iter()
         .filter_map(|found| {
            let start = usize::try_from(found.whole.start).ok()?;
            let end = usize::try_from(found.whole.end).ok()?;
            (start < end
               && end <= content.len()
               && content.is_char_boundary(start)
               && content.is_char_boundary(end))
            .then_some((start, end))
         })
         .collect()
   })
}

fn covered(content: &str, found: &[(usize, usize)], cover: Cover) -> String {
   match cover {
      Cover::Message => format!("||{}||", content.replace("||", "")),
      Cover::Words => {
         let mut out = String::with_capacity(content.len() + found.len() * 4);
         let mut copied = 0;
         for &(start, end) in found {
            if start < copied {
               continue;
            }
            out.push_str(&content[copied..start]);
            out.push_str("||");
            out.push_str(&content[start..end]);
            out.push_str("||");
            copied = end;
         }
         out.push_str(&content[copied..]);
         out
      },
   }
}

fn quoted(text: &str) -> String {
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for letter in text.chars() {
      match letter {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         '\n' => out.push_str("\\n"),
         '\r' => out.push_str("\\r"),
         '\t' => out.push_str("\\t"),
         letter if u32::from(letter) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(letter))),
         letter => out.push(letter),
      }
   }
   out.push('"');
   out
}

fn blur_attachments(message: &Value) {
   let Some(attachments) = message.get("attachments") else {
      return;
   };
   let items = attachments.items();
   if items.is_empty() {
      return;
   }
   for attachment in &items {
      let flags = attachment.get("flags").and_then(|flags| flags.unsigned()).unwrap_or(0);
      attachment.set("flags", &(flags | SPOILER_FLAG).to_string());
   }
   let list = format!("[{}]", items.iter().map(Value::to_text).collect::<Vec<_>>().join(","));
   message.set("attachments", &list);
}

fn warn(message: &Value) -> bool {
   let author = message.get("author").and_then(|author| author.get("id")).and_then(|id| id.unsigned());
   if author.is_some() && author == current_user() {
      return false;
   }
   let Some(content) = message.get("content").and_then(|content| content.text()) else {
      return false;
   };
   if content.is_empty() {
      return false;
   }
   let found = spans(&content);
   if found.is_empty() {
      return false;
   }
   let options = Options::load();
   message.set("content", &quoted(&covered(&content, &found, options.cover)));
   if options.blur_media {
      blur_attachments(message);
   }
   true
}

struct ContentWarning;

#[velacord_sdk::plugin(
   grants: [rewrite, discord_write],
   settings: Options,
   tags: Hook,
   description: "Blurs messages that contain words you pick until you click them",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ContentWarning {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         intercept(Hook::Created.into(), Event::MessageCreate.name(), all)
            .map_err(|err| format!("no message events: {err:?}"))?,
         intercept(Hook::Updated.into(), Event::MessageUpdate.name(), all)
            .map_err(|err| format!("no message events: {err:?}"))?,
      ];
      let interceptors = vec![intercept_responses(Hook::MessagesGet.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      })];
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.interceptors = interceptors;
      });
      reload();
      Ok(())
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      let json = payload.json();
      if warn(&json)
         && let Err(err) = set_raw_json(payload, &json.to_text())
      {
         write(Level::Warn, &format!("a message was not blurred: {err:?}"));
      }
      Verdict::Keep
   }

   async fn discord_rewrite_response(
      _tag: Hook,
      _request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if !(200..300).contains(&status) || STATE.with_borrow(|state| state.pattern.is_none()) {
         return None;
      }
      let list = Value::parse(&body.text()?)?;
      if list.kind() != Kind::Array {
         return None;
      }
      let items = list.items();
      let mut changed = false;
      for message in &items {
         changed |= warn(message);
      }
      if !changed {
         return None;
      }
      Some(Response {
         status,
         body: format!("[{}]", items.iter().map(Value::to_text).collect::<Vec<_>>().join(",")),
      })
   }

   async fn setting_changed(key: OptionsKey, _options: Options) {
      if key == OptionsKey::Words {
         reload();
         let count = words_in(&Options::load().words).len();
         if count > 0 {
            toast(&format!("Watching for {count} trigger words. New messages will be blurred"));
         }
      }
   }
}
