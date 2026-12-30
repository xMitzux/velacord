use std::collections::HashMap;

use velacord_sdk::{
   app,
   clock,
   clock::Moment,
   events,
   events::{
      Event,
      Heard,
   },
   lists,
   lists::{
      Label,
      RuleSet,
      Which,
   },
   past,
};

const MUTED: u32 = 0xFF94_9BA4;
const DM_KEYS: &str = "00000000000000000000:%";
impl Length {
   const fn chars(self) -> usize {
      match self {
         Self::Short => 16,
         Self::Medium => 28,
         Self::Long => 40,
      }
   }
}

velacord_sdk::options! {
   length = one_of Length {
      Short "Short",
      *Medium "Medium",
      Long "Long",
   },
      "Preview length",
      "How much of the last message to show";

   show_time = switch(on),
      "Time of the last message",
      "Add when the last message was sent";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Ready,
}

#[derive(Clone)]
struct Last {
   message: u64,
   mine:    bool,
   text:    String,
}

#[derive(Default)]
struct State {
   people: HashMap<u64, u64>,
   last:   HashMap<u64, Last>,
   length: usize,
   time:   bool,
   rules:  Option<RuleSet>,
}

velacord_sdk::memory! {
   STATE: State;
}

async fn direct_messages() -> HashMap<u64, u64> {
   let query = "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.recipient_ids[0]') FROM \
                channels WHERE k LIKE ? AND json_extract(CAST(v AS TEXT), '$.type') = 1";
   match past::ask(query.to_owned(), vec![DM_KEYS.to_owned()]).await {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter_map(|row| Some((row.id(0)?, row.id(1)?)))
            .collect()
      },
      Err(err) => {
         app::warn(&format!("reading direct messages: {err}"));
         HashMap::new()
      },
   }
}

async fn last_messages(me: Option<u64>) -> HashMap<u64, Last> {
   let query = "SELECT substr(m.k, 1, 20), substr(m.k, 22), json_extract(CAST(m.v AS TEXT), \
                '$.content'), json_extract(CAST(m.v AS TEXT), '$.author.id') FROM messages m \
                JOIN (SELECT MAX(k) AS newest FROM messages GROUP BY substr(k, 1, 20)) last ON \
                m.k = last.newest";
   match past::ask(query.to_owned(), Vec::new()).await {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter_map(|row| {
               let channel = row.id(0)?;
               let message = row.id(1)?;
               let text = row.any_text(2).unwrap_or_default();
               let author = row.id(3);
               Some((channel, Last {
                  message,
                  mine: author.is_some() && author == me,
                  text,
               }))
            })
            .collect()
      },
      Err(err) => {
         app::warn(&format!("reading the last messages: {err}"));
         HashMap::new()
      },
   }
}

fn shorten(text: &str, most: usize) -> String {
   let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.is_empty() {
      return "Attachment".to_owned();
   }
   if flat.chars().count() <= most {
      return flat;
   }
   let cut = flat.chars().take(most).collect::<String>();
   format!("{}…", cut.trim_end())
}

fn when(message: u64) -> String {
   let sent = Moment::here(clock::made(message));
   if sent.day() == clock::today() {
      return sent.time();
   }
   let date = sent.date();
   format!("{} {}", date.day, &date.month_name()[..3])
}

fn label(last: &Last, most: usize, time: bool) -> String {
   let text = shorten(&last.text, most);
   let text = if last.mine {
      format!("You: {text}")
   } else {
      text
   };
   if time {
      format!("{text} · {}", when(last.message))
   } else {
      text
   }
}

fn publish() {
   STATE.with_borrow(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      let marks = state
         .people
         .iter()
         .filter_map(|(channel, user)| {
            let last = state.last.get(channel)?;
            Some(Label {
               about: *user,
               text:  label(last, state.length, state.time),
               color: Some(MUTED),
            })
         })
         .collect::<Vec<_>>();
      if let Err(err) = rules.label(&marks) {
         app::warn(&format!("showing previews: {}", err.name()));
      }
   });
}

fn take_options(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.length = options.length.chars();
      state.time = options.show_time;
   });
}

async fn reload() {
   let me = app::me();
   let people = direct_messages().await;
   let mut last = last_messages(me).await;
   last.retain(|channel, _| people.contains_key(channel));
   STATE.with_borrow_mut(|state| {
      state.people = people;
      state.last = last;
   });
   publish();
}

async fn arrived(payload: &Heard) {
   if payload.guild().is_some() {
      return;
   }
   let (Some(channel), Some(message)) = (payload.channel(), payload.id("id")) else {
      return;
   };
   let known = STATE.with_borrow(|state| state.people.contains_key(&channel));
   if !known {
      let people = direct_messages().await;
      if !people.contains_key(&channel) {
         return;
      }
      STATE.with_borrow_mut(|state| state.people = people);
   }
   let mine = payload.author().is_some() && payload.author() == app::me();
   let text = payload.content().unwrap_or_default();
   STATE.with_borrow_mut(|state| {
      state.last.insert(channel, Last {
         message,
         mine,
         text,
      });
   });
   publish();
}

struct MessagePeek;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   tags: Hook,
   description: "Shows the last message and its time next to each person in your DM list",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MessagePeek {
   async fn start() -> Result<(), String> {
      if !lists::powers(Which::Chats).mark {
         app::note("this Discord build cannot label the DM list");
         return Ok(());
      }
      let list_rules = lists::rules(Which::Chats).map_err(|err| err.name().to_owned())?;
      events::watch([
         (Hook::Created, Event::MessageCreate),
         (Hook::Ready, Event::Ready),
      ]);
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
      });
      take_options(&Options::load());
      reload().await;
      Ok(())
   }

   async fn changed(_key: OptionsKey, options: Options) {
      take_options(&options);
      publish();
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::Created {
         arrived(payload).await;
      } else {
         reload().await;
      }
   }
}
