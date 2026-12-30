use std::collections::{
   BTreeMap,
   HashMap,
};

use velacord_sdk::{
   Hold,
   Spot,
   ToJson as _,
   Trouble,
   app,
   build,
   clock::Moment,
   commands,
   commands::{
      Call,
      Slash,
   },
   events,
   events::{
      Heard,
      Only,
   },
   menus::Choice,
   names,
   past,
   screen,
   screen::Shown,
   store,
   view::{
      Align,
      Button,
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Part,
      Scroll,
      Stack,
      Touch,
   },
};

const PEOPLE_KEY: &str = "people";
const SAVE_DELAY_MS: u32 = 5000;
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
   _mounted: Shown,
}

#[derive(Default)]
struct State {
   people: BTreeMap<String, Person>,
   saving: bool,
}

velacord_sdk::memory! {
   STATE: State;
   PAGE: Option<Page>;
}

fn read_storage() {
   let saved = store::load::<BTreeMap<String, Person>>(PEOPLE_KEY).unwrap_or_default();
   STATE.with_borrow_mut(|state| state.people = saved);
}

fn save_now() {
   let json = STATE.with_borrow(|state| state.people.to_json());
   if let Err(err) = store::write(PEOPLE_KEY, &json) {
      app::warn(&format!("i-remember-you: saving: {}", err.name()));
   }
}

fn write_shortly() {
   let start = STATE.with_borrow_mut(|state| !std::mem::replace(&mut state.saving, true));
   if start {
      app::later(Hook::Save, 0);
   }
}

fn remember(
   id: String,
   username: Option<String>,
   name: Option<String>,
   mark: impl FnOnce(&mut Person),
) {
   if id == "0" || app::me().is_some_and(|me| me.to_string() == id) {
      return;
   }
   let at = app::clock();
   STATE.with_borrow_mut(|state| {
      let person = state.people.entry(id).or_insert_with(|| {
         Person {
            first: at,
            ..Person::default()
         }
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
   let friends = names::friends()
      .await
      .ok_or("your friends could not be read")?;
   for person in names::people(&friends.into_iter().collect::<Vec<_>>()).await {
      if let Some(id) = person.id {
         let known = |person: &mut Person| person.friend = true;
         remember(id.to_string(), person.username, person.global_name, known);
      }
   }
   let chats = past::ask(
      "SELECT json_extract(CAST(v AS TEXT), '$.recipient_ids') FROM channels \
       WHERE json_extract(CAST(v AS TEXT), '$.type') IN (1, 3)"
         .to_owned(),
      Vec::new(),
   )
   .await?;
   let chats = chats.rows.iter().flat_map(|row| row.list(0));
   let ids = chats.filter_map(|id| id.as_id()).collect::<Vec<_>>();
   let mut found = names::people(&ids).await;
   let mut found: HashMap<u64, names::Person> = found
      .drain(..)
      .filter_map(|person| Some((person.id?, person)))
      .collect();
   for id in ids {
      let person = found.remove(&id).unwrap_or_default();
      let known = |person: &mut Person| person.dm = true;
      remember(id.to_string(), person.username, person.global_name, known);
   }
   save_now();
   Ok(())
}

fn from_message(payload: &Heard) {
   let json = payload;
   let Some(author) = json.at("author") else {
      return;
   };
   let Some(id) = author
      .at("id")
      .and_then(|id| id.as_text().or_else(|| id.as_id().map(|id| id.to_string())))
   else {
      return;
   };
   if author.truth("bot") == Some(true) {
      return;
   }
   let username = author.text("username");
   let name = author.text("global_name");
   if payload.guild().is_none() && json.at("guild_id").is_none() {
      remember(id, username, name, |person| person.dm = true);
      write_shortly();
      return;
   }
   let Some(me) = app::me().map(|me| me.to_string()) else {
      return;
   };
   let mentions_me = json.at("mentions").is_some_and(|mentions| {
      mentions
         .items()
         .iter()
         .any(|mention| mention.text("id").as_deref() == Some(me.as_str()))
   });
   let replies_to_me = json
      .text("referenced_message/author/id")
      .is_some_and(|replied| replied == me);
   if mentions_me || replies_to_me {
      remember(id, username, name, |person| person.server = true);
      write_shortly();
   }
}

fn day_text(at: u64) -> String {
   Moment::utc(at).date().short()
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
   let username = if person.username.is_empty() {
      "unknown username".to_owned()
   } else {
      format!("@{}", person.username)
   };
   let shown = if person.name.is_empty() || person.name == person.username {
      username
   } else {
      format!("{} ({username})", person.name)
   };
   format!(
      "{shown} · ID {id} · {} · last seen {}",
      kinds(person),
      day_text(person.last)
   )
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
   sorted()
      .iter()
      .map(|(id, person)| line(id, person))
      .collect::<Vec<_>>()
      .join("\n")
}

fn node(tag: Hook, component: &Part) -> Result<Node, Trouble> {
   Node::new(tag.into(), component)
}

fn button(tag: Hook, label: &str, style: ButtonLook) -> Result<Node, Trouble> {
   node(tag, &Part::from(Button::new(label, style)))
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
   let username = if person.username.is_empty() {
      "unknown username".to_owned()
   } else {
      format!("@{}", person.username)
   };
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
   if count == 0 {
      "\u{2014}".to_owned()
   } else {
      count.to_string()
   }
}

fn bring_page() -> Result<(), Trouble> {
   let people = sorted();
   let stack = |gap, align| Stack::new(gap, align);
   let root = node(
      Hook::Part,
      &Part::Column(stack(Gap::Medium, Align::Stretch)),
   )?;
   let mut nodes = Vec::new();
   let summary = match people.len() {
      0 => "Nobody saved yet. People show up here once you chat with them.".to_owned(),
      1 => {
         "1 person saved on this device. Keep a copy somewhere safe in case you lose your account."
            .to_owned()
      },
      count => {
         format!(
            "{count} people saved on this device. Keep a copy somewhere safe in case you lose your account."
         )
      },
   };
   let count = |test: fn(&Person) -> bool| people.iter().filter(|(_, person)| test(person)).count();
   if let Some(overview) = build::card(Some("Saved on this device"), Some(VIOLET)) {
      if let Some(tiles) = build::row(0, Gap::Small) {
         build::add(
            &tiles,
            build::stat(
               "People",
               &count_or_dash(people.len()),
               Some("in total"),
               Some(VIOLET),
            ),
         );
         build::add(
            &tiles,
            build::stat(
               "Friends",
               &count_or_dash(count(|person| person.friend)),
               None,
               Some(GREEN),
            ),
         );
         build::add(
            &tiles,
            build::stat(
               "DMs",
               &count_or_dash(count(|person| person.dm)),
               Some("you wrote with"),
               Some(BLUE),
            ),
         );
         build::add(
            &tiles,
            build::stat(
               "Servers",
               &count_or_dash(count(|person| person.server)),
               Some("seen in servers"),
               Some(GOLD),
            ),
         );
         overview.put(&tiles, None);
      }
      build::add(&overview, build::text(&summary, Lettering::Quiet));
      root.put(&overview, None);
      nodes.push(overview);
   }
   let actions = node(Hook::Part, &Part::Row(stack(Gap::Small, Align::Middle)))?;
   for (tag, label, style) in [
      (Hook::CopyText, "Copy it as text", ButtonLook::Main),
      (Hook::CopyJson, "Copy as JSON", ButtonLook::Second),
      (Hook::Forget, "Forget everyone", ButtonLook::Danger),
   ] {
      let action = button(tag, label, style)?;
      actions.put(&action, None);
      nodes.push(action);
   }
   root.put(&actions, None);
   nodes.push(actions);
   let list = node(
      Hook::Part,
      &Part::Scroll(Scroll {
         tallest: None,
         columns: 1,
      }),
   )?;
   if !people.is_empty()
      && let Some(card) = build::card(Some("Everyone"), None)
   {
      for (index, (id, person)) in people.iter().enumerate() {
         if index > 0 {
            build::add(&card, build::line());
         }
         let Some(entry) = build::column(0, Gap::Tiny) else {
            continue;
         };
         if let Some(head) = build::row(0, Gap::Small) {
            build::add(&head, build::text(&shown_name(person), Lettering::Label));
            if person.friend {
               build::add(&head, build::badge("Friend", GREEN));
            }
            entry.put(&head, None);
         }
         build::add(
            &entry,
            build::text(&entry_detail(id, person), Lettering::Quiet),
         );
         card.put(&entry, None);
      }
      list.put(&card, None);
      nodes.push(card);
   }
   root.put(&list, None);
   nodes.push(list);
   let mounted = screen::open_page("People you talked with", &root)?;
   nodes.push(root);
   PAGE.set(Some(Page {
      _nodes:   nodes,
      _mounted: mounted,
   }));
   Ok(())
}

async fn forget_everyone() {
   let picked = screen::ask(
      Some("Forget everyone?".to_owned()),
      Some("This deletes the saved list on this device. It can't be undone.".to_owned()),
      vec![
         Choice::new("Forget everyone").risky(),
         Choice::new("Keep the list"),
      ],
   )
   .await;
   if picked != Some(0) {
      screen::toast("All of it is still there");
      return;
   }
   STATE.with_borrow_mut(|state| state.people.clear());
   save_now();
   PAGE.take();
   screen::toast("The saved list was deleted");
}

struct IRememberYou;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Keeps a list on your device of friends and people you chat with, so you can find them again if you lose your account",
   version: "1.1.2",
   author: "Velacord",
   warning: "Saves on this PC a list of your friends, the people in your DMs and everyone who mentions you or replies to you",
)]
impl Plugin for IRememberYou {
   async fn start() -> Result<(), String> {
      read_storage();
      Slash::new(
         "remembered",
         "Shows the people you talked with, saved on this device",
      )
      .needed(Hook::Command)?;
      let all = Only::ALL;
      events::listen(Hook::Messages, events::Event::MessageCreate, all)
         .offer("new messages are not tracked");
      if let Err(err) = gather().await {
         app::note(&format!("i-remember-you: {err}"));
      }
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      from_message(payload);
   }

   async fn later(tag: Hook, _id: u64) {
      if tag == Hook::Save {
         app::sleep(SAVE_DELAY_MS).await;
         STATE.with_borrow_mut(|state| state.saving = false);
         save_now();
      }
   }

   async fn run(_tag: Hook, _call: Call) -> commands::Answer {
      if let Err(err) = bring_page() {
         app::warn(&format!("i-remember-you: {}", err.name()));
         screen::toast("Couldn't open the list");
      }
      commands::Answer::Nothing
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      if !matches!(event, Touch::Pressed) {
         return;
      }
      match tag {
         Hook::CopyText => {
            screen::copy(&as_text());
            screen::toast("List copied as text");
         },
         Hook::CopyJson => {
            screen::copy(&STATE.with_borrow(|state| state.people.to_json()));
            screen::toast("List copied as JSON");
         },
         Hook::Forget => forget_everyone().await,
         _ => {},
      }
   }
}
