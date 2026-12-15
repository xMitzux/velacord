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
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for letter in text.chars() {
      match letter {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         letter if u32::from(letter) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(letter))),
         letter => out.push(letter),
      }
   }
   out.push('"');
   out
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

fn date(ms: u64) -> String {
   let days = i64::try_from(ms / DAY_MS).unwrap_or(0) + 719_468;
   let era = days.div_euclid(146_097);
   let day_of_era = days - era * 146_097;
   let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
   let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
   let shifted_month = (5 * day_of_year + 2) / 153;
   let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
   let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
   let year = year_of_era + era * 400 + i64::from(month <= 2);
   let month_name = usize::try_from(month - 1).ok().and_then(|index| MONTHS.get(index)).copied().unwrap_or("");
   format!("{day} {month_name} {year}")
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
   version: "1.0.1",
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
