mod cache;
mod clock;
mod kit;
mod opts;
mod page;
mod presence;

use std::cell::{
   Cell as Flag,
   RefCell,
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
      defer,
      now,
      sleep,
   },
   log::{
      Level,
      write,
   },
   settings::define,
   storage,
   types::Place,
   ui::{
      ButtonStyle,
      Choice,
      Decorator,
      Node,
      Piece,
      Rendered,
      Space,
      TextStyle,
      add_profile_section,
      choose,
      toast,
   },
};

const HOOK_PRESENCE: u32 = 1;
const HOOK_SAVE: u32 = 2;
const COMMAND: u32 = 3;
const SECTION: u32 = 4;
const PAGE_ROOT: u32 = 10;
const WIPE: u32 = 11;
const KEY: &str = "people";
const PEOPLE_LIMIT: usize = 1500;
const PER_PERSON: usize = 15;
const ON_PROFILE: usize = 6;
const SHOWN: usize = 80;
const SAVE_DELAY_MS: u32 = 15_000;
const VIOLET: u32 = 0x7C_5CF6;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Status {
   text: String,
   at:   u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Person {
   user:     u64,
   name:     String,
   statuses: Vec<Status>,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Subscription>,
   command: Option<Command>,
   section: Option<Decorator>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static PEOPLE: RefCell<Option<Vec<Person>>> = const { RefCell::new(None) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
}

fn with_people<R>(work: impl FnOnce(&mut Vec<Person>) -> R) -> R {
   PEOPLE.with_borrow_mut(|people| {
      let list = people.get_or_insert_with(|| {
         storage::get(KEY)
            .and_then(|text| Vec::<Person>::parse(&text))
            .unwrap_or_default()
      });
      work(list)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let json = with_people(|people| {
      if people.len() > PEOPLE_LIMIT {
         people.sort_by_key(|person| std::cmp::Reverse(person.statuses.last().map_or(0, |status| status.at)));
         people.truncate(PEOPLE_LIMIT);
      }
      people.to_json()
   });
   if let Err(err) = storage::set(KEY, &json) {
      write(Level::Warn, &format!("saving status history: {}", err.name()));
      toast("Couldn't save the status history");
   }
}

async fn on_seen(seen: presence::Seen) {
   if !presence::is_friend(seen.user) || !seen.after.online() {
      return;
   }
   let Some(text) = seen.after.custom.clone() else {
      return;
   };
   let latest = with_people(|people| {
      people
         .iter()
         .find(|person| person.user == seen.user)
         .and_then(|person| person.statuses.last().map(|status| status.text.clone()))
   });
   if latest.as_deref() == Some(text.as_str()) {
      return;
   }
   let name = cache::user_name(seen.user).await;
   let at = now();
   with_people(|people| {
      let index = match people.iter().position(|person| person.user == seen.user) {
         Some(index) => index,
         None => {
            people.push(Person {
               user: seen.user,
               name: name.clone(),
               statuses: Vec::new(),
            });
            people.len() - 1
         },
      };
      let person = &mut people[index];
      person.name = name;
      person.statuses.retain(|status| status.text != text);
      person.statuses.push(Status { text, at });
      if person.statuses.len() > PER_PERSON {
         let extra = person.statuses.len() - PER_PERSON;
         person.statuses.drain(..extra);
      }
   });
   save_soon();
   STATE.with_borrow(|state| {
      if let Some(section) = &state.section {
         section.invalidate(Some(seen.user));
      }
   });
}

fn profile_lines(user: u64) -> Option<String> {
   let statuses = with_people(|people| {
      people
         .iter()
         .find(|person| person.user == user)
         .map(|person| person.statuses.clone())
   })?;
   if statuses.len() < 2 {
      return None;
   }
   let lines = statuses
      .iter()
      .rev()
      .skip(1)
      .take(ON_PROFILE)
      .map(|status| format!("\u{201c}{}\u{201d} \u{b7} {}", status.text, clock::date(status.at)))
      .collect::<Vec<_>>();
   Some(lines.join("\n"))
}

fn build() -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let mut recent = with_people(|people| {
      people
         .iter()
         .flat_map(|person| person.statuses.iter().map(|status| (person.name.clone(), status.clone())))
         .collect::<Vec<_>>()
   });
   recent.sort_by_key(|(_, status)| std::cmp::Reverse(status.at));
   if recent.is_empty() {
      kit::add(
         &column,
         kit::text(
            "Nothing saved yet. Your friends' custom statuses show up here as they change while your Discord is open.",
            TextStyle::Muted,
         ),
      );
   }
   let card = kit::card(Some("Latest custom statuses"), Some(VIOLET))?;
   for (name, status) in recent.iter().take(SHOWN) {
      kit::add(
         &card,
         kit::text(&format!("{} \u{b7} {name} \u{b7} \u{201c}{}\u{201d}", clock::stamp(status.at), status.text), TextStyle::Body),
      );
   }
   column.insert(&card, None);
   kit::add(&column, kit::button(WIPE, "Delete the status history", ButtonStyle::Danger));
   Some(column)
}

fn open() {
   if page::open("Status history", PAGE_ROOT) {
      page::fill(build());
   }
}

async fn wipe() {
   let picked = choose(
      Some("Delete the status history?".to_owned()),
      Some("This deletes every custom status saved so far.".to_owned()),
      vec![
         Choice {
            label:  "Delete".to_owned(),
            icon:   None,
            danger: true,
         },
         Choice {
            label:  "Cancel".to_owned(),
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
   with_people(Vec::clear);
   save_now();
   toast("Status history deleted");
   if page::is_open() {
      page::fill(build());
   }
}

struct StatusHistory;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Remembers your friends' earlier custom statuses and shows them on their profile and with /statushistory",
   warning: "Saves your friends' custom statuses on this PC",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StatusHistory {
   async fn init() -> Result<(), String> {
      define(&[
         opts::button("open", "Open the status history", "Shows the latest custom statuses of your friends"),
         opts::button("wipe", "Delete the status history", "Deletes every custom status saved so far"),
      ]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for event in presence::EVENTS {
         match subscribe(HOOK_PRESENCE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share custom statuses with plugins".to_owned());
      }
      let section = add_profile_section(SECTION, "Earlier statuses", 40)
         .inspect_err(|err| write(Level::Info, &format!("no profile section: {}", err.name())))
         .ok();
      let command = register(COMMAND, "statushistory", "See your friends' latest custom statuses", None)
         .inspect_err(|err| write(Level::Info, &format!("no /statushistory: {err:?}")))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.section = section;
         state.command = command;
      });
      presence::load_friends().await;
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      for seen in presence::handle(&payload.event(), &payload.json()) {
         on_seen(seen).await;
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      let text = profile_lines(id)?;
      Some(Rendered {
         pieces: vec![Piece {
            text,
            color: None,
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open();
      Outcome::None
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         "open" => open(),
         "wipe" => wipe().await,
         _ => {},
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => page::close(),
         (WIPE, Event::Press) => wipe().await,
         _ => {},
      }
   }
}
