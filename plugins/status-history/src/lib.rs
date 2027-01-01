use velacord_sdk::{
   Spot,
   ToJson as _,
   app,
   build,
   clock,
   commands,
   commands::{
      Call,
      Slash,
   },
   events,
   events::Heard,
   friends,
   marks,
   marks::{
      Drawing,
      Marker,
   },
   names,
   options,
   options::OptionRow,
   page,
   screen,
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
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
   section: Option<Marker>,
}

velacord_sdk::memory! {
   STATE: State;
   PEOPLE: Option<Vec<Person>>;
   SAVING: Cell<bool>;
}

fn with_people<R>(work: impl FnOnce(&mut Vec<Person>) -> R) -> R {
   PEOPLE.with_borrow_mut(|people| {
      let list = people.get_or_insert_with(|| store::load::<Vec<Person>>(KEY).unwrap_or_default());
      work(list)
   })
}

fn write_shortly() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let json = with_people(|people| {
      if people.len() > PEOPLE_LIMIT {
         people.sort_by_key(|person| {
            std::cmp::Reverse(person.statuses.last().map_or(0, |status| status.at))
         });
         people.truncate(PEOPLE_LIMIT);
      }
      people.to_json()
   });
   if let Err(err) = store::write(KEY, &json) {
      app::warn(&format!("saving status history: {}", err.name()));
      screen::toast("Couldn't save the status history");
   }
}

async fn on_seen(seen: friends::Seen) {
   if !friends::is_friend(seen.user) || !seen.after.online() {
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
   let name = names::person(seen.user).await;
   let at = app::clock();
   with_people(|people| {
      let index = match people.iter().position(|person| person.user == seen.user) {
         Some(index) => index,
         None => {
            people.push(Person {
               user:     seen.user,
               name:     name.clone(),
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
   write_shortly();
   STATE.with_borrow(|state| {
      if let Some(section) = &state.section {
         section.refresh(Some(seen.user));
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
      .map(|status| {
         format!(
            "\u{201c}{}\u{201d} \u{b7} {}",
            status.text,
            clock::short_date(status.at)
         )
      })
      .collect::<Vec<_>>();
   Some(lines.join("\n"))
}

fn build() -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let mut recent = with_people(|people| {
      people
         .iter()
         .flat_map(|person| {
            person
               .statuses
               .iter()
               .map(|status| (person.name.clone(), status.clone()))
         })
         .collect::<Vec<_>>()
   });
   recent.sort_by_key(|(_, status)| std::cmp::Reverse(status.at));
   if recent.is_empty() {
      build::add(
         &column,
         build::text(
            "Nothing saved yet. Your friends' custom statuses show up here as they change while your Discord is open.",
            Lettering::Quiet,
         ),
      );
   }
   let card = build::card(Some("Latest custom statuses"), Some(VIOLET))?;
   for (name, status) in recent.iter().take(SHOWN) {
      build::add(
         &card,
         build::text(
            &format!(
               "{} \u{b7} {name} \u{b7} \u{201c}{}\u{201d}",
               clock::short_recent(status.at),
               status.text
            ),
            Lettering::Normal,
         ),
      );
   }
   column.put(&card, None);
   build::add(
      &column,
      build::button(WIPE, "Delete the status history", ButtonLook::Danger),
   );
   Some(column)
}

fn open() {
   if page::open("Status history", PAGE_ROOT) {
      page::fill(build());
   }
}

async fn wipe() {
   let picked = screen::ask(
      Some("Delete the status history?".to_owned()),
      Some("This deletes every custom status saved so far.".to_owned()),
      screen::risky_or_cancel("Delete"),
   )
   .await;
   if picked != Some(0) {
      screen::toast("All of it is still there");
      return;
   }
   with_people(Vec::clear);
   save_now();
   screen::toast("Status history deleted");
   if page::is_open() {
      page::fill(build());
   }
}

struct StatusHistory;

#[velacord_sdk::plugin(
   description: "Remembers your friends' earlier custom statuses and shows them on their profile and with /statushistory",
   warning: "Saves your friends' custom statuses on this PC",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StatusHistory {
   async fn start() -> Result<(), String> {
      options::show(&[
         OptionRow::button([
            "open",
            "Open the status history",
            "Shows the latest custom statuses of your friends",
         ]),
         OptionRow::button([
            "wipe",
            "Delete the status history",
            "Deletes every custom status saved so far",
         ]),
      ]);
      if !events::watch(friends::EVENTS.map(|event| (HOOK_PRESENCE, event))) {
         return Err("This Discord version doesn't share custom statuses with plugins".to_owned());
      }
      let section = marks::add_section(SECTION, "Earlier statuses", 40)
         .inspect_err(|err| {
            app::note(&format!(
               "the profile stays without its section: {}",
               err.name()
            ))
         })
         .ok();
      Slash::new("statushistory", "See your friends' latest custom statuses").offer(COMMAND);
      STATE.with_borrow_mut(|state| {
         state.section = section;
      });
      friends::load().await;
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      for seen in friends::handle(&payload.name, payload) {
         on_seen(seen).await;
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         app::sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let text = profile_lines(id)?;
      Some(Drawing::words(text, None))
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open();
      commands::Answer::Nothing
   }

   async fn pressed(key: String) {
      if key == "wipe" {
         wipe().await;
      } else {
         open();
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => page::close(),
         (WIPE, Touch::Pressed) => wipe().await,
         _ => {},
      }
   }

   async fn account(_user: u64) {
      friends::switched().await;
   }
}
