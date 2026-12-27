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
      now,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   storage,
   ui::{
      Decorator,
      Piece,
      Rendered,
      add_profile_section,
   },
};
use velacord_sdk::Event;

const MOST_PEOPLE: usize = 20_000;
const MOST_NAMES: usize = 12;
const DAY_MS: u64 = 86_400_000;
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum NameKind {
   Username,
   DisplayName,
}

impl NameKind {
   const fn key(self) -> &'static str {
      match self {
         Self::Username => "u",
         Self::DisplayName => "d",
      }
   }

   fn from_key(key: &str) -> Option<Self> {
      match key {
         "u" => Some(Self::Username),
         "d" => Some(Self::DisplayName),
         _ => None,
      }
   }
}

#[derive(Clone)]
struct Seen {
   kind:  NameKind,
   name:  String,
   since: u64,
}

#[derive(Default)]
struct State {
   known:   HashMap<u64, Vec<Seen>>,
   people:  usize,
   hooks:   Vec<Subscription>,
   section: Option<Decorator>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn storage_key(user: u64) -> String {
   format!("u{user}")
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

fn load(user: u64) -> Option<Vec<Seen>> {
   let list = Value::parse(&storage::get(&storage_key(user))?)?;
   Some(
      list
         .items()
         .iter()
         .filter_map(|item| {
            Some(Seen {
               kind:  NameKind::from_key(&item.get("k")?.text()?)?,
               name:  item.get("n")?.text()?,
               since: item.get("t").and_then(|time| time.unsigned()).unwrap_or(0),
            })
         })
         .collect(),
   )
}

fn save(user: u64, names: &[Seen]) {
   let list = names
      .iter()
      .map(|seen| format!("{{\"k\":\"{}\",\"n\":{},\"t\":{}}}", seen.kind.key(), quoted(&seen.name), seen.since))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = storage::set(&storage_key(user), &format!("[{list}]")) {
      write(Level::Warn, &format!("name-history: saving failed: {err:?}"));
   }
}

fn latest(names: &[Seen], kind: NameKind) -> Option<&str> {
   names.iter().rev().find(|seen| seen.kind == kind).map(|seen| seen.name.as_str())
}

fn history_of(user: u64) -> Option<Vec<Seen>> {
   if let Some(names) = STATE.with_borrow(|state| state.known.get(&user).cloned()) {
      return Some(names);
   }
   let names = load(user)?;
   STATE.with_borrow_mut(|state| state.known.insert(user, names.clone()));
   Some(names)
}

fn note(user: u64, username: Option<String>, display: Option<String>) {
   if Some(user) == current_user() {
      return;
   }
   let stored = history_of(user);
   let is_new = stored.is_none();
   if is_new && STATE.with_borrow(|state| state.people >= MOST_PEOPLE) {
      return;
   }
   let mut names = stored.unwrap_or_default();
   let mut changed = false;
   let at = now();
   for (kind, value) in [(NameKind::Username, username), (NameKind::DisplayName, display)] {
      let Some(value) = value.filter(|value| !value.trim().is_empty()) else {
         continue;
      };
      if latest(&names, kind) != Some(value.as_str()) {
         names.push(Seen {
            kind,
            name: value,
            since: at,
         });
         changed = true;
      }
   }
   if !changed {
      return;
   }
   while names.len() > MOST_NAMES {
      names.remove(0);
   }
   save(user, &names);
   STATE.with_borrow_mut(|state| {
      if is_new {
         state.people += 1;
      }
      state.known.insert(user, names);
      if !is_new
         && let Some(section) = state.section.as_ref()
      {
         section.invalidate(Some(user));
      }
   });
}

fn text_field(object: &Value, key: &str) -> Option<String> {
   object.get(key).filter(|value| value.kind() == Kind::Text).and_then(|value| value.text())
}

fn read_user(user: &Value) {
   let Some(id) = user.get("id").and_then(|id| id.text().and_then(|id| id.parse().ok()).or_else(|| id.unsigned()))
   else {
      return;
   };
   if user.get("bot").and_then(|bot| bot.boolean()) == Some(true) {
      return;
   }
   let username = text_field(user, "username");
   if username.is_none() {
      return;
   }
   note(id, username, text_field(user, "global_name"));
}

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn civil_from_days(days: i64) -> (i64, usize, i64) {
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
   (year, month, left + 1)
}

fn date(ms: u64) -> String {
   let (year, month, day) = civil_from_days(i64::try_from(ms / DAY_MS).unwrap_or(0));
   format!("{day} {} {year}", MONTHS[month])
}

fn past_line(names: &[Seen], kind: NameKind, label: &str) -> Option<String> {
   let of_kind = names.iter().filter(|seen| seen.kind == kind).collect::<Vec<_>>();
   if of_kind.len() < 2 {
      return None;
   }
   let past = of_kind
      .windows(2)
      .rev()
      .map(|pair| format!("{} (until {})", pair[0].name, date(pair[1].since)))
      .collect::<Vec<_>>()
      .join(", ");
   Some(format!("{label}: {past}"))
}

struct NameHistory;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Remembers the names people used before and shows them on their profile",
   version: "1.0.2",
   author: "Velacord",
   warning: "Saves the names of people you come across on this PC",
)]
impl Plugin for NameHistory {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = [
         Event::MessageCreate.name(),
         Event::GuildMemberUpdate.name(),
         Event::RelationshipAdd.name(),
         Event::RelationshipUpdate.name(),
         "PRESENCE_UPDATE",
      ]
      .into_iter()
      .filter_map(|event| {
         subscribe(0, event, all)
            .inspect_err(|err| write(Level::Info, &format!("name-history: no {event}: {err:?}")))
            .ok()
      })
      .collect::<Vec<_>>();
      if hooks.is_empty() {
         return Err("no events to learn names from".to_owned());
      }
      let section = add_profile_section(0, "Past names", 50).map_err(|err| err.name().to_owned())?;
      let people = storage::keys().iter().filter(|key| key.starts_with('u')).count();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.section = Some(section);
         state.people = people;
      });
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      for key in ["author", "user"] {
         if let Some(user) = json.get(key).filter(|user| user.kind() == Kind::Object) {
            read_user(&user);
         }
      }
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      let names = history_of(id)?;
      let lines = [
         past_line(&names, NameKind::DisplayName, "Display names"),
         past_line(&names, NameKind::Username, "Usernames"),
      ]
      .into_iter()
      .flatten()
      .collect::<Vec<_>>();
      if lines.is_empty() {
         return None;
      }
      Some(Rendered {
         pieces: vec![Piece {
            text:  lines.join("\n"),
            color: None,
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }
}
