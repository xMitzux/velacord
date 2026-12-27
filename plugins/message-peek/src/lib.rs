use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      local_offset,
      now,
   },
   lists::{
      Mark,
      Marked,
      Rules,
      SideList,
      abilities,
      rules_for,
   },
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
};
use velacord_sdk::Event;

const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
const DAY_MS: i64 = 86_400_000;
const MUTED: u32 = 0xFF94_9BA4;
const DM_KEYS: &str = "00000000000000000000:%";
const MONTHS: [&str; 12] = [
   "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Length {
   #[choice(value = "short", label = "Short")]
   Short,
   #[default]
   #[choice(value = "medium", label = "Medium")]
   Medium,
   #[choice(value = "long", label = "Long")]
   Long,
}

impl Length {
   const fn chars(self) -> usize {
      match self {
         Self::Short => 16,
         Self::Medium => 28,
         Self::Long => 40,
      }
   }
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "length",
      title = "Preview length",
      description = "How much of the last message to show",
      default = Length::Medium
   )]
   length:    Length,
   #[setting(
      key = "showTime",
      title = "Show the time",
      description = "Add when the last message was sent",
      default = true
   )]
   show_time: bool,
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
   rules:  Option<Rules>,
   hooks:  Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   cell_text(cell)?.trim().parse().ok()
}

async fn direct_messages() -> HashMap<u64, u64> {
   let query = "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.recipient_ids[0]') FROM \
                channels WHERE k LIKE ? AND json_extract(CAST(v AS TEXT), '$.type') = 1";
   match sql(query.to_owned(), vec![DM_KEYS.to_owned()]).await {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter_map(|row| Some((cell_id(row.first())?, cell_id(row.get(1))?)))
            .collect()
      },
      Err(err) => {
         write(Level::Warn, &format!("reading direct messages: {err}"));
         HashMap::new()
      },
   }
}

async fn last_messages(me: Option<u64>) -> HashMap<u64, Last> {
   let query = "SELECT substr(m.k, 1, 20), substr(m.k, 22), json_extract(CAST(m.v AS TEXT), \
                '$.content'), json_extract(CAST(m.v AS TEXT), '$.author.id') FROM messages m \
                JOIN (SELECT MAX(k) AS newest FROM messages GROUP BY substr(k, 1, 20)) last ON \
                m.k = last.newest";
   match sql(query.to_owned(), Vec::new()).await {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter_map(|row| {
               let channel = cell_id(row.first())?;
               let message = cell_id(row.get(1))?;
               let text = cell_text(row.get(2)).unwrap_or_default();
               let author = cell_id(row.get(3));
               Some((channel, Last {
                  message,
                  mine: author.is_some() && author == me,
                  text,
               }))
            })
            .collect()
      },
      Err(err) => {
         write(Level::Warn, &format!("reading the last messages: {err}"));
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

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn month_and_day(days: i64) -> (usize, i64) {
   let guess = 1970 + (days * 400).div_euclid(146_097);
   let year = guess + i64::from(new_year(guess + 1) <= days) - i64::from(new_year(guess) > days);
   let mut left = days - new_year(year);
   let mut month = 0;
   for length in month_lengths(year) {
      if left < length {
         break;
      }
      left -= length;
      month += 1;
   }
   (month, left + 1)
}

fn civil(millis: i64) -> (usize, i64, i64, i64) {
   let minutes = millis.div_euclid(60_000);
   let (month, day) = month_and_day(minutes.div_euclid(1440));
   let clock = minutes.rem_euclid(1440);
   (month, day, clock / 60, clock % 60)
}

fn local(millis: u64) -> i64 {
   let offset = local_offset(millis).map_or(0, |seconds| i64::from(seconds) * 1000);
   i64::try_from(millis).unwrap_or(i64::MAX) + offset
}

fn when(message: u64) -> String {
   let sent = (message >> 22) + DISCORD_EPOCH_MS;
   let (sent, today) = (local(sent), local(now()));
   let (month, day, hour, minute) = civil(sent);
   if sent.div_euclid(DAY_MS) == today.div_euclid(DAY_MS) {
      format!("{hour:02}:{minute:02}")
   } else {
      format!("{day} {}", MONTHS.get(month).copied().unwrap_or(""))
   }
}

fn label(last: &Last, most: usize, time: bool) -> String {
   let text = shorten(&last.text, most);
   let text = if last.mine { format!("You: {text}") } else { text };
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
            Some(Marked {
               id:   *user,
               mark: Mark {
                  text:  label(last, state.length, state.time),
                  color: Some(MUTED),
               },
            })
         })
         .collect::<Vec<_>>();
      if let Err(err) = rules.mark(&marks) {
         write(Level::Warn, &format!("showing previews: {}", err.name()));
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
   let me = current_user();
   let people = direct_messages().await;
   let mut last = last_messages(me).await;
   last.retain(|channel, _| people.contains_key(channel));
   STATE.with_borrow_mut(|state| {
      state.people = people;
      state.last = last;
   });
   publish();
}

async fn arrived(payload: &Payload) {
   if payload.guild().is_some() {
      return;
   }
   let (Some(channel), Some(message)) = (payload.channel(), payload.id()) else {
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
   let mine = payload.author().is_some() && payload.author() == current_user();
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
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Shows the last message and its time next to each person in your DM list",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MessagePeek {
   async fn init() -> Result<(), String> {
      if !abilities(SideList::DirectMessages).mark {
         write(Level::Info, "this Discord build cannot label the DM list");
         return Ok(());
      }
      let list_rules = rules_for(SideList::DirectMessages).map_err(|err| err.name().to_owned())?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [(Hook::Created, Event::MessageCreate), (Hook::Ready, Event::Ready)] {
         match subscribe(hook.into(), event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Warn, &format!("no {} events: {err:?}", event.name())),
         }
      }
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.hooks = hooks;
      });
      take_options(&Options::load());
      reload().await;
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      take_options(&options);
      publish();
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Created => arrived(payload).await,
         Hook::Ready => reload().await,
      }
   }
}
