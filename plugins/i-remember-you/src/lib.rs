mod kit;

use std::{
   cell::RefCell,
   collections::BTreeMap,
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
   stores::{
      Cell,
      sql,
   },
   types::Place,
   ui::{
      Align,
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      Scroll,
      Space,
      Stack,
      TextStyle,
      UiError,
      choose,
      copy,
      open_page,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

const PEOPLE_KEY: &str = "people";
const SAVE_DELAY_MS: u32 = 5000;
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const DAY_MS: u64 = 86_400_000;
const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x5B_8DEF;
const GOLD: u32 = 0xF6_C453;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Command,
   Messages,
   Save,
   Part,
   CopyText,
   CopyJson,
   Forget,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Person {
   username: String,
   name:     String,
   friend:   bool,
   dm:       bool,
   server:   bool,
   first:    u64,
   last:     u64,
}

struct Page {
   _nodes:   Vec<Node>,
   _mounted: Mounted,
}

#[derive(Default)]
struct State {
   people:       BTreeMap<String, Person>,
   saving:       bool,
   _command:     Option<Command>,
   _hooks:       Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

fn id_text(key: &str) -> String {
   let trimmed = key.trim_start_matches('0');
   if trimmed.is_empty() { "0".to_owned() } else { trimmed.to_owned() }
}

fn load_saved() {
   let saved = storage::get(PEOPLE_KEY)
      .and_then(|text| BTreeMap::<String, Person>::parse(&text))
      .unwrap_or_default();
   STATE.with_borrow_mut(|state| state.people = saved);
}

fn save_now() {
   let json = STATE.with_borrow(|state| state.people.to_json());
   if let Err(err) = storage::set(PEOPLE_KEY, &json) {
      write(Level::Warn, &format!("i-remember-you: saving: {}", err.name()));
   }
}

fn save_soon() {
   let start = STATE.with_borrow_mut(|state| !std::mem::replace(&mut state.saving, true));
   if start {
      defer(Hook::Save.into(), 0);
   }
}

fn remember(id: String, username: Option<String>, name: Option<String>, mark: impl FnOnce(&mut Person)) {
   if id == "0" || current_user().is_some_and(|me| me.to_string() == id) {
      return;
   }
   let at = now();
   STATE.with_borrow_mut(|state| {
      let person = state.people.entry(id).or_insert_with(|| Person {
         first: at,
         ..Person::default()
      });
      if let Some(username) = username.filter(|username| !username.is_empty()) {
         person.username = username;
      }
      if let Some(name) = name.filter(|name| !name.is_empty()) {
         person.name = name;
      }
      person.last = at;
      mark(person);
   });
}

async fn gather() -> Result<(), String> {
   let friends = sql(
      "SELECT r.k, json_extract(CAST(r.v AS TEXT), '$.type'), \
       json_extract(CAST(u.v AS TEXT), '$.username'), json_extract(CAST(u.v AS TEXT), '$.global_name') \
       FROM relationships r LEFT JOIN users u ON u.k = r.k"
         .to_owned(),
      Vec::new(),
   )
   .await?;
   for row in &friends.rows {
      let kind = text_of(row.get(1)).and_then(|kind| kind.parse::<i64>().ok());
      if kind != Some(1) {
         continue;
      }
      let Some(key) = text_of(row.first()) else {
         continue;
      };
      remember(id_text(&key), text_of(row.get(2)), text_of(row.get(3)), |person| person.friend = true);
   }
   let chats = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.recipient_ids') FROM channels \
       WHERE json_extract(CAST(v AS TEXT), '$.type') IN (1, 3)"
         .to_owned(),
      Vec::new(),
   )
   .await?;
   let mut ids = Vec::new();
   for row in &chats.rows {
      let Some(list) = text_of(row.first()).and_then(|text| Value::parse(&text)) else {
         continue;
      };
      for item in list.items() {
         if let Some(id) = item.unsigned().map(|id| id.to_string()).or_else(|| item.text()) {
            ids.push(id);
         }
      }
   }
   for id in ids {
      let names = sql(
         "SELECT json_extract(CAST(v AS TEXT), '$.username'), json_extract(CAST(v AS TEXT), '$.global_name') \
          FROM users WHERE k = ? LIMIT 1"
            .to_owned(),
         vec![format!("{:0>20}", id)],
      )
      .await
      .ok();
      let row = names.as_ref().and_then(|rows| rows.rows.first());
      let username = row.and_then(|row| text_of(row.first()));
      let name = row.and_then(|row| text_of(row.get(1)));
      remember(id, username, name, |person| person.dm = true);
   }
   save_now();
   Ok(())
}

fn from_message(payload: &Payload) {
   let json = payload.json();
   let Some(author) = json.get("author") else {
      return;
   };
   let Some(id) = author.get("id").and_then(|id| id.text().or_else(|| id.unsigned().map(|id| id.to_string()))) else {
      return;
   };
   if author.get("bot").and_then(|bot| bot.boolean()) == Some(true) {
      return;
   }
   let username = author.get("username").and_then(|name| name.text());
   let name = author.get("global_name").and_then(|name| name.text());
   if payload.guild().is_none() && json.get("guild_id").is_none() {
      remember(id, username, name, |person| person.dm = true);
      save_soon();
      return;
   }
   let Some(me) = current_user().map(|me| me.to_string()) else {
      return;
   };
   let mentions_me = json.get("mentions").is_some_and(|mentions| {
      mentions
         .items()
         .iter()
         .any(|mention| mention.get("id").and_then(|id| id.text()).as_deref() == Some(me.as_str()))
   });
   let replies_to_me = json
      .get("referenced_message")
      .and_then(|message| message.get("author")?.get("id")?.text())
      .is_some_and(|replied| replied == me);
   if mentions_me || replies_to_me {
      remember(id, username, name, |person| person.server = true);
      save_soon();
   }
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

fn day_text(at: u64) -> String {
   let (year, month, day) = civil_from_days(i64::try_from(at / DAY_MS).unwrap_or(0));
   format!("{day} {} {year}", MONTHS[month])
}

fn kinds(person: &Person) -> String {
   let mut found = Vec::new();
   if person.friend {
      found.push("friend");
   }
   if person.dm {
      found.push("DMs");
   }
   if person.server {
      found.push("servers");
   }
   found.join(", ")
}

fn line(id: &str, person: &Person) -> String {
   let username = if person.username.is_empty() { "unknown username".to_owned() } else { format!("@{}", person.username) };
   let shown = if person.name.is_empty() || person.name == person.username {
      username
   } else {
      format!("{} ({username})", person.name)
   };
   format!("{shown} · ID {id} · {} · last seen {}", kinds(person), day_text(person.last))
}

fn sorted() -> Vec<(String, Person)> {
   let mut people = STATE.with_borrow(|state| {
      state
         .people
         .iter()
         .map(|(id, person)| (id.clone(), person.clone()))
         .collect::<Vec<_>>()
   });
   people.sort_by(|left, right| right.1.last.cmp(&left.1.last));
   people
}

fn as_text() -> String {
   sorted().iter().map(|(id, person)| line(id, person)).collect::<Vec<_>>().join("\n")
}

fn node(tag: Hook, component: &Component) -> Result<Node, UiError> {
   Node::create(tag.into(), component)
}

fn button(tag: Hook, label: &str, style: ButtonStyle) -> Result<Node, UiError> {
   node(tag, &Component::Button(Button {
      label: label.to_owned(),
      icon: None,
      style,
      active: false,
      disabled: false,
   }))
}

fn shown_name(person: &Person) -> String {
   if !person.name.is_empty() {
      person.name.clone()
   } else if !person.username.is_empty() {
      format!("@{}", person.username)
   } else {
      "Unknown user".to_owned()
   }
}

fn entry_detail(id: &str, person: &Person) -> String {
   let username = if person.username.is_empty() { "unknown username".to_owned() } else { format!("@{}", person.username) };
   let mut parts = Vec::new();
   if (!person.name.is_empty() && person.name != person.username) || person.username.is_empty() {
      parts.push(username);
   }
   parts.push(format!("ID {id}"));
   let found = kinds(person);
   if !found.is_empty() {
      parts.push(found);
   }
   parts.push(format!("last seen {}", day_text(person.last)));
   parts.join(" · ")
}

fn count_or_dash(count: usize) -> String {
   if count == 0 { "\u{2014}".to_owned() } else { count.to_string() }
}

fn show_page() -> Result<(), UiError> {
   let people = sorted();
   let stack = |gap, align| Stack {
      gap,
      align,
      wrap: false,
   };
   let root = node(Hook::Part, &Component::Column(stack(Space::Md, Align::Stretch)))?;
   let mut nodes = Vec::new();
   let summary = match people.len() {
      0 => "Nobody saved yet. People show up here once you chat with them.".to_owned(),
      1 => "1 person saved on this device. Keep a copy somewhere safe in case you lose your account.".to_owned(),
      count => format!("{count} people saved on this device. Keep a copy somewhere safe in case you lose your account."),
   };
   let count = |test: fn(&Person) -> bool| people.iter().filter(|(_, person)| test(person)).count();
   if let Some(overview) = kit::card(Some("Saved on this device"), Some(VIOLET)) {
      if let Some(tiles) = kit::row(0, Space::Sm) {
         kit::add(&tiles, kit::stat("People", &count_or_dash(people.len()), Some("in total"), Some(VIOLET)));
         kit::add(&tiles, kit::stat("Friends", &count_or_dash(count(|person| person.friend)), None, Some(GREEN)));
         kit::add(&tiles, kit::stat("DMs", &count_or_dash(count(|person| person.dm)), Some("you wrote with"), Some(BLUE)));
         kit::add(&tiles, kit::stat("Servers", &count_or_dash(count(|person| person.server)), Some("seen in servers"), Some(GOLD)));
         overview.insert(&tiles, None);
      }
      kit::add(&overview, kit::text(&summary, TextStyle::Muted));
      root.insert(&overview, None);
      nodes.push(overview);
   }
   let actions = node(Hook::Part, &Component::Row(stack(Space::Sm, Align::Center)))?;
   for (tag, label, style) in [
      (Hook::CopyText, "Copy as text", ButtonStyle::Primary),
      (Hook::CopyJson, "Copy as JSON", ButtonStyle::Secondary),
      (Hook::Forget, "Forget everyone", ButtonStyle::Danger),
   ] {
      let action = button(tag, label, style)?;
      actions.insert(&action, None);
      nodes.push(action);
   }
   root.insert(&actions, None);
   nodes.push(actions);
   let list = node(Hook::Part, &Component::Scroll(Scroll {
      max_height: None,
      columns:    1,
   }))?;
   if !people.is_empty()
      && let Some(card) = kit::card(Some("Everyone"), None)
   {
      for (index, (id, person)) in people.iter().enumerate() {
         if index > 0 {
            kit::add(&card, kit::divider());
         }
         let Some(entry) = kit::column(0, Space::Xs) else {
            continue;
         };
         if let Some(head) = kit::row(0, Space::Sm) {
            kit::add(&head, kit::text(&shown_name(person), TextStyle::Label));
            if person.friend {
               kit::add(&head, kit::badge("Friend", GREEN));
            }
            entry.insert(&head, None);
         }
         kit::add(&entry, kit::text(&entry_detail(id, person), TextStyle::Muted));
         card.insert(&entry, None);
      }
      list.insert(&card, None);
      nodes.push(card);
   }
   root.insert(&list, None);
   nodes.push(list);
   let mounted = open_page("People you talked with", &root)?;
   nodes.push(root);
   PAGE.set(Some(Page {
      _nodes:   nodes,
      _mounted: mounted,
   }));
   Ok(())
}

async fn forget_everyone() {
   let picked = choose(
      Some("Forget everyone?".to_owned()),
      Some("This deletes the saved list on this device. It can't be undone.".to_owned()),
      vec![
         velacord::plugin::ui::Choice {
            label:  "Forget everyone".to_owned(),
            icon:   None,
            danger: true,
         },
         velacord::plugin::ui::Choice {
            label:  "Keep the list".to_owned(),
            icon:   None,
            danger: false,
         },
      ],
   )
   .await;
   if picked != Some(0) {
      toast("Nothing was deleted");
      return;
   }
   STATE.with_borrow_mut(|state| state.people.clear());
   save_now();
   PAGE.take();
   toast("The saved list was deleted");
}

struct IRememberYou;

#[velacord_sdk::plugin(
   grants: [gateway],
   tags: Hook,
   description: "Keeps a list on your device of friends and people you chat with, so you can find them again if you lose your account",
   version: "1.1.1",
   author: "Velacord",
   warning: "Saves on this PC a list of your friends, the people in your DMs and everyone who mentions you or replies to you",
)]
impl Plugin for IRememberYou {
   async fn init() -> Result<(), String> {
      load_saved();
      let command = register(
         Hook::Command.into(),
         "remembered",
         "Shows the people you talked with, saved on this device",
         None,
      )
      .map_err(|err| format!("no /remembered: {err:?}"))?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = match subscribe(Hook::Messages.into(), GatewayEvent::MessageCreate.name(), all) {
         Ok(subscription) => vec![subscription],
         Err(err) => {
            write(Level::Info, &format!("i-remember-you: new messages are not tracked: {err:?}"));
            Vec::new()
         },
      };
      STATE.with_borrow_mut(|state| {
         state._command = Some(command);
         state._hooks = hooks;
      });
      if let Err(err) = gather().await {
         write(Level::Info, &format!("i-remember-you: {err}"));
      }
      Ok(())
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      from_message(payload);
   }

   async fn deferred(tag: Hook, _id: u64) {
      if tag == Hook::Save {
         sleep(SAVE_DELAY_MS).await;
         STATE.with_borrow_mut(|state| state.saving = false);
         save_now();
      }
   }

   async fn command(_tag: Hook, _args: String, _place: Place) -> Outcome {
      if let Err(err) = show_page() {
         write(Level::Warn, &format!("i-remember-you: {}", err.name()));
         toast("Couldn't open the list");
      }
      Outcome::None
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      if !matches!(event, Event::Press) {
         return;
      }
      match tag {
         Hook::CopyText => {
            copy(&as_text());
            toast("List copied as text");
         },
         Hook::CopyJson => {
            copy(&STATE.with_borrow(|state| state.people.to_json()));
            toast("List copied as JSON");
         },
         Hook::Forget => forget_everyone().await,
         _ => {},
      }
   }
}
