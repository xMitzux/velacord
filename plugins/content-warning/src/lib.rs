use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   pattern::{
      Matcher,
      Mode,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
};

const SPOILER_FLAG: u64 = 1 << 3;

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Offers)]
enum Cover {
   #[default]
   #[offer(value = "message", label = "The whole message")]
   Message,
   #[offer(value = "words", label = "Only the trigger words")]
   Words,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "flagged",
      title = "Trigger words",
      about = "Words or phrases, one per line or separated by commas. Upper and lower case don't matter",
      usual = "",
      lines
   )]
   words:      String,
   #[option(
      key = "cover",
      title = "What to blur",
      about = "Blur the whole message or only the words that matched",
      usual = Cover::Message
   )]
   cover:      Cover,
   #[option(
      key = "blurMedia",
      title = "Also blur pictures and files",
      about = "Mark the attachments of a matching message as spoilers too",
      usual = true
   )]
   blur_media: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Updated,
   MessagesGet,
}

#[derive(Default)]
struct State {
   pattern:      Option<Matcher>,
   hooks:        Vec<Listener>,
   interceptors: Vec<rest::Watch>,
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

fn build(options: &Options) -> Option<Matcher> {
   let words = words_in(&options.words);
   if words.is_empty() {
      return None;
   }
   let source = words
      .iter()
      .map(|word| escape(word))
      .collect::<Vec<_>>()
      .join("|");
   match Matcher::new(&source, Mode::EVERY | Mode::ANY_CASE | Mode::UNICODE) {
      Ok(pattern) => Some(pattern),
      Err(err) => {
         app::warn(&format!("trigger words don't form a pattern: {err}"));
         screen::toast("Content Warning couldn't read one of your trigger words");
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
         .hits(content)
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
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         b'\n' => "\\n".to_owned(),
         byte => format!("\\u{byte:04x}"),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn blur_attachments(message: &Tree) {
   let Some(attachments) = message.at("attachments") else {
      return;
   };
   let items = attachments.items();
   if items.is_empty() {
      return;
   }
   for attachment in &items {
      let flags = attachment.id("flags").unwrap_or(0);
      attachment.change("flags", &(flags | SPOILER_FLAG).to_string());
   }
   let list = format!(
      "[{}]",
      items
         .iter()
         .map(|it| it.json(false))
         .collect::<Vec<_>>()
         .join(",")
   );
   message.change("attachments", &list);
}

fn warn(message: &Tree) -> bool {
   let author = message.id("author/id");
   if author.is_some() && author == app::me() {
      return false;
   }
   let Some(content) = message.text("content") else {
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
   message.change(
      "content",
      &quoted(&covered(&content, &found, options.cover)),
   );
   if options.blur_media {
      blur_attachments(message);
   }
   true
}

struct ContentWarning;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Blurs messages that contain words you pick until you click them",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ContentWarning {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let hooks = vec![
         events::listen_first(Hook::Created, Event::MessageCreate, all)
            .map_err(|err| format!("no message events: {err:?}"))?,
         events::listen_first(Hook::Updated, Event::MessageUpdate, all)
            .map_err(|err| format!("no message events: {err:?}"))?,
      ];
      let interceptors = vec![rest::hold_answers(
         Hook::MessagesGet,
         &Route::to(Endpoint::Messages).only(Method::Get),
      )];
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.interceptors = interceptors;
      });
      reload();
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      warn(payload);
      true
   }

   async fn held(_tag: Hook, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if !(200..300).contains(&status) || STATE.with_borrow(|state| state.pattern.is_none()) {
         return None;
      }
      if body.sort() == Kind::List {
         for message in body.items() {
            warn(&message);
         }
      }
      None
   }

   async fn changed(key: OptionsKey, _options: Options) {
      if key == OptionsKey::Words {
         reload();
         let count = words_in(&Options::load().words).len();
         if count > 0 {
            screen::toast(&format!(
               "Watching for {count} trigger words. New messages will be blurred"
            ));
         }
      }
   }
}
