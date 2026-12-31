use velacord_sdk::{
   Hold,
   ToJson,
   Tree,
   app,
   data::Kind,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   links,
   pattern::{
      Matcher,
      Mode,
   },
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
   stay,
};

const SPOILER_FLAG: u64 = 1 << 3;

velacord_sdk::options! {
   words as "flagged" = lines,
      "Trigger words",
      "Words or phrases, one per line or separated by commas. Upper and lower case don't matter";

   cover = one_of Cover {
      *Message "The whole message",
      Words "Only the trigger words",
   },
      "What to blur",
      "Blur the whole message or only the words that matched";

   blur_media = switch(on),
      "Also blur pictures and files",
      "Mark the attachments of a matching message as spoilers too";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Updated,
   MessagesGet,
}

#[derive(Default)]
struct State {
   pattern: Option<Matcher>,
}

const SPECIAL: &str = "\\^$.|?*+()[]{}/-";

velacord_sdk::memory! {
   STATE: State;
}

fn words_in(text: &str) -> Vec<String> {
   let words = text.split([',', '\n']).map(str::trim);
   words
      .filter(|word| !word.is_empty())
      .map(str::to_owned)
      .collect()
}

fn build(options: &Options) -> Option<Matcher> {
   let words = words_in(&options.words);
   if words.is_empty() {
      return None;
   }
   let mut source = String::new();
   for word in &words {
      if !source.is_empty() {
         source.push('|');
      }
      for letter in word.chars() {
         source.extend(SPECIAL.contains(letter).then_some('\\'));
         source.push(letter);
      }
   }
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

fn hidden(part: &str) -> String {
   format!("||{part}{}||", links::room_behind(part))
}

fn covered(content: &str, found: &[(usize, usize)], cover: Cover) -> String {
   match cover {
      Cover::Message => hidden(&content.replace("||", "")),
      Cover::Words => {
         let mut out = String::with_capacity(content.len() + found.len() * 4);
         let mut copied = 0;
         let addresses = links::find(content);
         for &(start, end) in found {
            let (start, end) = addresses
               .iter()
               .map(|link| &link.place)
               .find(|place| place.start < end && start < place.end)
               .map_or((start, end), |place| {
                  (start.min(place.start), end.max(place.end))
               });
            if start < copied {
               continue;
            }
            out.push_str(&content[copied..start]);
            out.push_str(&hidden(&content[start..end]));
            copied = end;
         }
         out.push_str(&content[copied..]);
         out
      },
   }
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
   let author = message.author();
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
      &covered(&content, &found, options.cover).to_json(),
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
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ContentWarning {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen_first(Hook::Created, Event::MessageCreate, all).needed("no message events")?;
      events::listen_first(Hook::Updated, Event::MessageUpdate, all).needed("no message events")?;
      stay(rest::hold_answers(
         Hook::MessagesGet,
         &Route::to(Endpoint::Messages).only(Method::Get),
      ));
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
