mod clock;
mod kit;
mod names;
mod page;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use exports::velacord::plugin::{
   commands_handler::Outcome,
   ui_handler::Event,
};
use velacord::plugin::{
   commands::{
      Command,
      register,
   },
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   settings::{
      Kind,
      Spec,
      Value as SettingValue,
      define,
   },
   storage,
   types::Place,
   ui::{
      ButtonStyle,
      Node,
      Space,
      TextStyle,
      copy,
      toast,
   },
};

use crate::page::Page;

const SNAPSHOT_LIMIT: usize = 400;
const FIRST_LOOK_MS: u32 = 20_000;
const LOOK_EVERY_MS: u32 = 3_600_000;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const ADMINISTRATOR: u64 = 8;

const HOOK_LOOP: u32 = 1;
const COMMAND: u32 = 3;
const PAGE_ROOT: u32 = 10;
const COPY_TEXT: u32 = 11;
const RESET: u32 = 12;
const COPY_ID: u32 = 13;

#[derive(Clone, Default, PartialEq, Eq, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Snapshot {
   #[json(rename = "d", default)]
   day:      i64,
   #[json(rename = "s", default)]
   servers:  u64,
   #[json(rename = "o", default)]
   owned:    u64,
   #[json(rename = "a", default)]
   admin:    u64,
   #[json(rename = "f", default)]
   friends:  u64,
   #[json(rename = "i", default)]
   incoming: u64,
   #[json(rename = "u", default)]
   outgoing: u64,
   #[json(rename = "b", default)]
   blocked:  u64,
   #[json(rename = "m", default)]
   dms:      u64,
   #[json(rename = "g", default)]
   groups:   u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct History {
   #[json(default)]
   since:     u64,
   #[json(default)]
   snapshots: Vec<Snapshot>,
}

struct Shown {
   page: Page,
   me:   u64,
}

thread_local! {
   static PAGE: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn storage_key(me: u64) -> String {
   format!("history-{me}")
}

fn load_history(me: u64) -> History {
   storage::get(&storage_key(me))
      .and_then(|text| History::parse(&text))
      .filter(|history| history.since > 0)
      .unwrap_or_else(|| {
         History {
            since: now(),
            ..History::default()
         }
      })
}

fn save_history(me: u64, history: &History) -> bool {
   match storage::set(&storage_key(me), &history.to_json()) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("account-stats: saving failed: {}", err.name()));
         false
      },
   }
}

fn define_settings() {
   define(&[Spec {
      key:         "open".to_owned(),
      title:       "Open account stats".to_owned(),
      description: Some(
         "See your account's age, servers, friends and requests and how they changed. You can also type /accountstats"
            .to_owned(),
      ),
      kind:        Kind::Button(None),
   }]);
}

fn number(cell: Option<&velacord::plugin::stores::Cell>) -> u64 {
   names::cell_text(cell).and_then(|text| text.parse().ok()).unwrap_or(0)
}

fn role_permissions(roles: &str) -> HashMap<u64, u64> {
   let Some(list) = Value::parse(roles) else {
      return HashMap::new();
   };
   let items = match list.kind() {
      JsonKind::Array => list.items(),
      JsonKind::Object => list.entries().into_iter().map(|(_, role)| role).collect(),
      _ => Vec::new(),
   };
   items
      .iter()
      .filter_map(|role| Some((role.get("id")?.unsigned()?, role.get("permissions")?.unsigned()?)))
      .collect()
}

fn id_list(text: &str) -> HashSet<u64> {
   Value::parse(text)
      .map(|list| list.items().iter().filter_map(Value::unsigned).collect())
      .unwrap_or_default()
}

async fn measure(me: u64) -> Snapshot {
   let mut snapshot = Snapshot {
      day: clock::day(now()),
      ..Snapshot::default()
   };
   let member_roles = names::rows(
      "SELECT substr(k, 1, 20), json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k LIKE ?",
      vec![format!("%:{me:020}")],
   )
   .await
   .into_iter()
   .filter_map(|row| {
      let guild = names::cell_text(row.first())?.parse::<u64>().ok()?;
      Some((guild, names::cell_text(row.get(1)).map(|text| id_list(&text)).unwrap_or_default()))
   })
   .collect::<HashMap<_, _>>();
   let guilds = names::rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.properties.owner_id'), \
       json_extract(CAST(v AS TEXT), '$.owner_id'), json_extract(CAST(v AS TEXT), '$.roles') FROM guilds",
      Vec::new(),
   )
   .await;
   for row in &guilds {
      let Some(guild) = names::cell_text(row.first()).and_then(|key| key.parse::<u64>().ok()) else {
         continue;
      };
      snapshot.servers += 1;
      let owner = names::cell_text(row.get(1))
         .or_else(|| names::cell_text(row.get(2)))
         .and_then(|id| id.parse::<u64>().ok());
      if owner == Some(me) {
         snapshot.owned += 1;
         snapshot.admin += 1;
         continue;
      }
      let permissions = names::cell_text(row.get(3)).map(|text| role_permissions(&text)).unwrap_or_default();
      let mine = member_roles.get(&guild);
      let admin = permissions.iter().any(|(role, bits)| {
         bits & ADMINISTRATOR != 0 && (*role == guild || mine.is_some_and(|mine| mine.contains(role)))
      });
      if admin {
         snapshot.admin += 1;
      }
   }
   for row in names::rows(
      "SELECT json_extract(CAST(v AS TEXT), '$.type'), COUNT(*) FROM relationships GROUP BY 1",
      Vec::new(),
   )
   .await
   {
      let count = number(row.get(1));
      match number(row.first()) {
         1 => snapshot.friends += count,
         2 => snapshot.blocked += count,
         3 => snapshot.incoming += count,
         4 => snapshot.outgoing += count,
         _ => {},
      }
   }
   for row in names::rows(
      "SELECT json_extract(CAST(v AS TEXT), '$.type'), COUNT(*) FROM channels \
       WHERE json_extract(CAST(v AS TEXT), '$.type') IN (1, 3) GROUP BY 1",
      Vec::new(),
   )
   .await
   {
      let count = number(row.get(1));
      match number(row.first()) {
         1 => snapshot.dms += count,
         3 => snapshot.groups += count,
         _ => {},
      }
   }
   snapshot
}

fn looks_loaded(snapshot: &Snapshot) -> bool {
   snapshot.servers + snapshot.friends + snapshot.dms + snapshot.groups > 0
}

async fn take_snapshot() -> Option<(u64, Snapshot)> {
   let me = current_user()?;
   let snapshot = measure(me).await;
   if !looks_loaded(&snapshot) {
      return None;
   }
   let mut history = load_history(me);
   let changed = match history.snapshots.iter_mut().find(|known| known.day == snapshot.day) {
      Some(known) if *known == snapshot => false,
      Some(known) => {
         *known = snapshot.clone();
         true
      },
      None => {
         history.snapshots.push(snapshot.clone());
         true
      },
   };
   if changed {
      history.snapshots.sort_by_key(|known| known.day);
      if history.snapshots.len() > SNAPSHOT_LIMIT {
         let extra = history.snapshots.len() - SNAPSHOT_LIMIT;
         history.snapshots.drain(..extra);
      }
      save_history(me, &history);
   }
   Some((me, snapshot))
}

fn created_at(id: u64) -> u64 {
   (id >> 22) + DISCORD_EPOCH
}

fn age_words(created: u64) -> String {
   let (from_year, from_month, from_day) = clock::civil(clock::day(created));
   let (to_year, to_month, to_day) = clock::civil(clock::day(now()));
   let month_gap = i64::try_from(to_month).unwrap_or(0) - i64::try_from(from_month).unwrap_or(0);
   let months = (to_year - from_year) * 12 + month_gap - i64::from(to_day < from_day);
   if months < 1 {
      let days = clock::day(now()) - clock::day(created);
      return page::plural(u64::try_from(days).unwrap_or(0), "day", "days");
   }
   let years = u64::try_from(months / 12).unwrap_or(0);
   let rest = u64::try_from(months % 12).unwrap_or(0);
   match (years, rest) {
      (0, rest) => page::plural(rest, "month", "months"),
      (years, 0) => page::plural(years, "year", "years"),
      (years, rest) => format!("{} and {}", page::plural(years, "year", "years"), page::plural(rest, "month", "months")),
   }
}

fn base_for(history: &History, days_back: i64) -> Option<Snapshot> {
   let target = clock::day(now()) - days_back;
   history.snapshots.iter().filter(|known| known.day <= target).max_by_key(|known| known.day).cloned()
}

fn change_words(now_value: u64, base: Option<&Snapshot>, pick: fn(&Snapshot) -> u64, days: u64) -> Option<String> {
   let before = pick(base?);
   let gap = i128::from(now_value) - i128::from(before);
   Some(match gap {
      0 => format!("no change in {days} days"),
      gap if gap > 0 => format!("+{gap} in {days} days"),
      gap => format!("\u{2212}{} in {days} days", -gap),
   })
}

type Row = (&'static str, fn(&Snapshot) -> u64);

const ROWS: [Row; 9] = [
   ("Servers", |snapshot| snapshot.servers),
   ("Servers you own", |snapshot| snapshot.owned),
   ("Servers you admin", |snapshot| snapshot.admin),
   ("Friends", |snapshot| snapshot.friends),
   ("Incoming friend requests", |snapshot| snapshot.incoming),
   ("Outgoing friend requests", |snapshot| snapshot.outgoing),
   ("Blocked", |snapshot| snapshot.blocked),
   ("Direct messages", |snapshot| snapshot.dms),
   ("Group DMs", |snapshot| snapshot.groups),
];

fn figures(current: &Snapshot, history: &History) -> Vec<(&'static str, u64, Vec<String>)> {
   let week = base_for(history, 7);
   let month = base_for(history, 30);
   ROWS
      .iter()
      .map(|&(label, pick)| {
         let value = pick(current);
         let changes = [
            change_words(value, week.as_ref(), pick, 7),
            change_words(value, month.as_ref(), pick, 30),
         ]
         .into_iter()
         .flatten()
         .collect::<Vec<_>>();
         (label, value, changes)
      })
      .collect()
}

fn lines(current: &Snapshot, history: &History) -> Vec<(String, String)> {
   figures(current, history)
      .into_iter()
      .map(|(label, value, changes)| {
         let detail = if changes.is_empty() {
            value.to_string()
         } else {
            format!("{value} · {}", changes.join(" · "))
         };
         (label.to_owned(), detail)
      })
      .collect()
}

fn history_note(history: &History) -> String {
   let note = format!("Counting since {}. One snapshot is kept per day.", clock::date(history.since));
   if base_for(history, 7).is_none() {
      format!("{note} Changes show up once there are snapshots from 7 and 30 days ago.")
   } else {
      note
   }
}

fn created_line(me: u64) -> String {
   format!("{}, {} ago", clock::date(created_at(me)), age_words(created_at(me)))
}

const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const RED: u32 = 0xED_4245;
const BLUE: u32 = 0x5B_8DEF;

const GROUPS: [(&str, std::ops::Range<usize>, u32); 3] = [
   ("Servers", 0..3, VIOLET),
   ("Friends", 3..7, GREEN),
   ("Direct messages", 7..9, BLUE),
];

fn content_node(me: u64, current: &Snapshot, history: &History) -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   if !looks_loaded(current) {
      kit::add(
         &column,
         kit::tinted(
            "Discord hasn't loaded your servers and friends yet. Open this page again in a moment.",
            TextStyle::Muted,
            RED,
         ),
      );
   }
   let account = kit::card(Some("Your account"), Some(VIOLET))?;
   let tiles = kit::row(0, Space::Sm)?;
   let created = created_at(me);
   kit::add(
      &tiles,
      kit::stat("Account created", &clock::date(created), Some(&format!("{} ago", age_words(created))), Some(VIOLET)),
   );
   account.insert(&tiles, None);
   kit::add(&account, kit::text(&history_note(history), TextStyle::Muted));
   column.insert(&account, None);
   let figures = figures(current, history);
   for (title, range, accent) in GROUPS {
      let card = kit::card(Some(title), Some(accent))?;
      let tiles = kit::row(0, Space::Sm)?;
      for (label, value, changes) in figures.get(range).unwrap_or_default() {
         let hint = if changes.is_empty() {
            None
         } else {
            Some(changes.join(" · "))
         };
         let tint = if *label == "Blocked" { RED } else { accent };
         kit::add(&tiles, kit::stat(label, &value.to_string(), hint.as_deref(), Some(tint)));
      }
      card.insert(&tiles, None);
      column.insert(&card, None);
   }
   let footer = kit::row(0, Space::Sm)?;
   kit::add(&footer, kit::button(COPY_TEXT, "Copy as text", ButtonStyle::Secondary));
   kit::add(&footer, kit::button(COPY_ID, "Copy your user ID", ButtonStyle::Secondary));
   kit::add(&footer, kit::button(RESET, "Delete snapshot history", ButtonStyle::Danger));
   column.insert(&footer, None);
   Some(column)
}

async fn fill_page() {
   let Some(me) = PAGE.with_borrow(|page| page.as_ref().map(|shown| shown.me)) else {
      return;
   };
   let current = match take_snapshot().await {
      Some((_, snapshot)) => snapshot,
      None => measure(me).await,
   };
   let history = load_history(me);
   let Some(fresh) = content_node(me, &current, &history) else {
      return;
   };
   PAGE.with_borrow_mut(|page| {
      if let Some(shown) = page.as_mut() {
         shown.page.fill(fresh);
      }
   });
}

async fn open_stats() {
   PAGE.set(None);
   let Some(me) = current_user() else {
      toast("Account stats are not ready yet, try again in a moment");
      return;
   };
   match Page::open("Account stats", PAGE_ROOT) {
      Some(page) => {
         PAGE.set(Some(Shown {
            page,
            me,
         }));
         fill_page().await;
      },
      None => toast("Couldn't open account stats"),
   }
}

async fn copy_text() {
   let Some(me) = current_user() else {
      return;
   };
   let current = measure(me).await;
   let history = load_history(me);
   let text = ["Account stats".to_owned(), format!("Account created: {}", created_line(me))]
      .into_iter()
      .chain(lines(&current, &history).into_iter().map(|(label, detail)| format!("{label}: {detail}")))
      .collect::<Vec<_>>()
      .join("\n");
   copy(&text);
   toast("Copied account stats");
}

async fn reset() {
   if !page::confirm(
      "Delete snapshot history?",
      "This deletes all daily snapshots. A new one is taken right away.",
      "Delete",
   )
   .await
   {
      toast("Nothing was deleted");
      return;
   }
   let Some(me) = current_user() else {
      return;
   };
   storage::delete(&storage_key(me));
   fill_page().await;
   toast("Snapshot history deleted");
}

struct AccountStats;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Shows your account's age, servers, friends, requests and DMs, and how they changed over the last 7 and 30 days",
   warning: "Saves one snapshot of these numbers per day on this PC",
   version: "1.1.2",
   author: "Velacord",
)]
impl Plugin for AccountStats {
   async fn init() -> Result<(), String> {
      define_settings();
      let command = register(COMMAND, "accountstats", "Shows your account's age, servers, friends and how they changed", None)
         .inspect_err(|err| write(Level::Info, &format!("account-stats: no /accountstats: {err:?}")))
         .ok();
      HELD.set(command);
      defer(HOOK_LOOP, 0);
      Ok(())
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag != HOOK_LOOP {
         return;
      }
      sleep(FIRST_LOOK_MS).await;
      loop {
         if take_snapshot().await.is_none() {
            write(Level::Debug, "account-stats: no snapshot yet, the cache is not ready");
         }
         sleep(LOOK_EVERY_MS).await;
      }
   }

   async fn setting_pressed(key: String) {
      if key == "open" {
         open_stats().await;
      }
   }

   async fn setting_changed(_key: String, _value: SettingValue) {}

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open_stats().await;
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (COPY_TEXT, Event::Press) => copy_text().await,
         (COPY_ID, Event::Press) => {
            if let Some(me) = current_user() {
               copy(&me.to_string());
               toast("Copied your user ID");
            }
         },
         (RESET, Event::Press) => reset().await,
         _ => {},
      }
   }
}
