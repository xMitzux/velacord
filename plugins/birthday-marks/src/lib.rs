use std::collections::BTreeMap;

use velacord_sdk::{
   Hold,
   Spot,
   Tree,
   Trouble,
   app,
   clock,
   clock::Date,
   lists,
   lists::{
      Label,
      RuleSet,
      Which,
   },
   menus,
   menus::{
      On,
      Row,
   },
   names,
   screen,
   screen::{
      Dialog,
      DialogSize,
      Note,
      Shown,
   },
   store,
   view,
   view::{
      Align,
      Button,
      ButtonLook,
      Gap,
      Input,
      InputLook,
      Node,
      Part,
      Stack,
   },
};

const BIRTHDAYS: &str = "birthdays";
const GREETED: &str = "greeted";
const LOOK_EVERY_MS: u32 = 60_000;
const CAKE_PINK: u32 = 0xFFEB_459E;
impl Ahead {
   const fn days(self) -> i64 {
      match self {
         Self::OnTheDay => 0,
         Self::ThreeDays => 3,
         Self::Week => 7,
      }
   }
}

velacord_sdk::options! {
   ahead = one_of Ahead {
      OnTheDay as "0" "Only on the day",
      *ThreeDays as "3" "Up to 3 days before",
      Week as "7" "Up to 7 days before",
   },
      "Show the cake",
      "How many days before a birthday the cake appears";

   remind = switch(on),
      "Remind me on the day",
      "Send one notification on each birthday";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Watch,
   Menu,
   Part,
   Field,
   Save,
   Remove,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Birthday {
   day:   i64,
   month: i64,
}

struct Editing {
   user:     u64,
   draft:    String,
   _nodes:   Vec<Node>,
   _mounted: Shown,
}

#[derive(Default)]
struct State {
   birthdays: BTreeMap<u64, Birthday>,
   ahead:     i64,
   remind:    bool,
   today:     i64,
   lists:     Vec<RuleSet>,
   shown:     Vec<(u64, String)>,
}

const LEAP_YEAR: i64 = 2000;

velacord_sdk::memory! {
   STATE: State;
   EDITING: Option<Editing>;
   ROUND: Cell<u64>;
}

fn days_until(today: i64, birthday: Birthday) -> i64 {
   in_leap_year(birthday).again(today).number() - today
}

fn parse_day(text: &str) -> Option<Birthday> {
   let mut numbers = text
      .split(|letter: char| !letter.is_ascii_digit())
      .filter(|part| !part.is_empty())
      .map(str::parse::<i64>);
   let day = numbers.next()?.ok()?;
   let month = numbers.next()?.ok()?;
   let birthday = Birthday { day, month };
   in_leap_year(birthday).exists().then_some(birthday)
}

fn spoken(birthday: Birthday) -> String {
   format!("{} {}", birthday.day, in_leap_year(birthday).month_name())
}

const fn in_leap_year(birthday: Birthday) -> Date {
   Date::new(LEAP_YEAR, birthday.month, birthday.day)
}

fn written(birthday: Birthday) -> String {
   format!("{:02}.{:02}", birthday.day, birthday.month)
}

fn load_birthdays() -> BTreeMap<u64, Birthday> {
   store::load::<Tree>(BIRTHDAYS)
      .map(|saved| {
         saved
            .entries()
            .into_iter()
            .filter_map(|(user, day)| Some((user.parse().ok()?, parse_day(&day.as_text()?)?)))
            .collect()
      })
      .unwrap_or_default()
}

fn save_birthdays(birthdays: &BTreeMap<u64, Birthday>) -> bool {
   let body = birthdays
      .iter()
      .map(|(user, birthday)| format!("\"{user}\":\"{}\"", written(*birthday)))
      .collect::<Vec<_>>()
      .join(",");
   match store::write(BIRTHDAYS, &format!("{{{body}}}")) {
      Ok(()) => true,
      Err(err) => {
         app::warn(&format!("saving birthdays: {}", err.name()));
         false
      },
   }
}

fn greeted_today(today: i64) -> Vec<u64> {
   let Some(saved) = store::load::<Tree>(GREETED) else {
      return Vec::new();
   };
   if saved.whole("day") != Some(today) {
      return Vec::new();
   }
   saved
      .at("people")
      .map(|people| {
         people
            .items()
            .iter()
            .filter_map(|user| user.as_text()?.parse().ok())
            .collect()
      })
      .unwrap_or_default()
}

fn remember_greeted(today: i64, people: &[u64]) {
   let list = people
      .iter()
      .map(|user| format!("\"{user}\""))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = store::write(GREETED, &format!("{{\"day\":{today},\"people\":[{list}]}}")) {
      app::warn(&format!("saving birthday reminders: {}", err.name()));
   }
}

fn mark_greeted(user: u64) {
   let today = clock::today();
   let mut people = greeted_today(today);
   if !people.contains(&user) {
      people.push(user);
      remember_greeted(today, &people);
   }
}

async fn its_name(user: u64) -> String {
   let name = names::find_person(user).await;
   name.unwrap_or_else(|| "Someone you saved".to_owned())
}

fn cake(days: i64) -> String {
   match days {
      0 => "🎂 today".to_owned(),
      1 => "🎂 tomorrow".to_owned(),
      days => format!("🎂 in {days}d"),
   }
}

fn publish() {
   STATE.with_borrow_mut(|state| {
      if state.lists.is_empty() {
         return;
      }
      let today = clock::today();
      let wanted = state
         .birthdays
         .iter()
         .filter_map(|(user, birthday)| {
            let days = days_until(today, *birthday);
            (days <= state.ahead).then(|| (*user, cake(days)))
         })
         .collect::<Vec<_>>();
      if wanted == state.shown {
         return;
      }
      let marks = wanted
         .iter()
         .map(|(user, text)| {
            Label {
               about: *user,
               text:  text.clone(),
               color: Some(CAKE_PINK),
            }
         })
         .collect::<Vec<_>>();
      let mut all_shown = true;
      for rules in &state.lists {
         if let Err(err) = rules.label(&marks) {
            app::warn(&format!("showing birthdays: {}", err.name()));
            all_shown = false;
         }
      }
      if all_shown {
         state.shown = wanted;
      }
   });
}

async fn greet() {
   let (remind, birthdays) = STATE.with_borrow(|state| (state.remind, state.birthdays.clone()));
   if !remind {
      return;
   }
   let today = clock::today();
   let mut greeted = greeted_today(today);
   let due = birthdays
      .iter()
      .filter(|(user, birthday)| days_until(today, **birthday) == 0 && !greeted.contains(user))
      .map(|(user, _)| *user)
      .collect::<Vec<_>>();
   if due.is_empty() {
      return;
   }
   greeted.extend(&due);
   remember_greeted(today, &greeted);
   for user in due {
      let name = its_name(user).await;
      screen::notify(&Note::new(
         "Birthday today 🎂",
         &format!("It's {name}'s birthday today"),
      ));
   }
}

async fn look() {
   let today = clock::today();
   let changed = STATE.with_borrow_mut(|state| std::mem::replace(&mut state.today, today) != today);
   if changed {
      publish();
      greet().await;
   }
}

fn node(tag: Hook, component: &Part) -> Result<Node, Trouble> {
   Node::new(tag.into(), component)
}

fn button(tag: Hook, label: &str, style: ButtonLook) -> Result<Node, Trouble> {
   node(tag, &Part::from(Button::new(label, style)))
}

fn show_editor(user: u64, name: &str) -> Result<(), Trouble> {
   let current = STATE.with_borrow(|state| state.birthdays.get(&user).copied());
   let initial = current.map(written).unwrap_or_default();
   let stack = |align| Stack::new(Gap::Small, align);
   let root = node(Hook::Part, &Part::Column(stack(Align::Stretch)))?;
   let field = node(
      Hook::Field,
      &Part::Input(Input {
         text:       initial.clone(),
         hint:       "Day and month, like 24.12".to_owned(),
         look:       InputLook::Normal,
         many_lines: false,
      }),
   )?;
   root.put(&field, None);
   let footer = node(Hook::Part, &Part::Row(stack(Align::End)))?;
   let mut nodes = Vec::new();
   if current.is_some() {
      let remove = button(Hook::Remove, "Remove birthday", ButtonLook::Danger)?;
      footer.put(&remove, None);
      nodes.push(remove);
   }
   let save = button(Hook::Save, "Save birthday", ButtonLook::Main)?;
   footer.put(&save, None);
   nodes.push(save);
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Set birthday".to_owned(),
         subtitle: Some(format!(
            "{name} · Only you see this. The year is not needed."
         )),
         size:     DialogSize::Small,
      },
      &root,
      Some(&footer),
   )?;
   nodes.extend([root, field, footer]);
   EDITING.set(Some(Editing {
      user,
      draft: initial,
      _nodes: nodes,
      _mounted: mounted,
   }));
   Ok(())
}

fn finish_saving() {
   let Some((user, draft)) =
      EDITING.with_borrow(|editing| editing.as_ref().map(|open| (open.user, open.draft.clone())))
   else {
      return;
   };
   let Some(birthday) = parse_day(&draft) else {
      screen::toast("Type the day and month like 24.12");
      return;
   };
   EDITING.take();
   let saved = STATE.with_borrow_mut(|state| {
      let before = state.birthdays.insert(user, birthday);
      let saved = save_birthdays(&state.birthdays);
      if !saved {
         match before {
            Some(before) => state.birthdays.insert(user, before),
            None => state.birthdays.remove(&user),
         };
      }
      saved
   });
   if !saved {
      screen::toast("Could not save the birthday, please try again");
      return;
   }
   if days_until(clock::today(), birthday) == 0 {
      mark_greeted(user);
   }
   publish();
   screen::toast(&format!("Birthday saved: {}", spoken(birthday)));
}

fn finish_removing() {
   let Some(user) = EDITING.take().map(|open| open.user) else {
      return;
   };
   let saved = STATE.with_borrow_mut(|state| {
      let Some(before) = state.birthdays.remove(&user) else {
         return true;
      };
      let saved = save_birthdays(&state.birthdays);
      if !saved {
         state.birthdays.insert(user, before);
      }
      saved
   });
   if !saved {
      screen::toast("Could not remove the birthday, please try again");
      return;
   }
   publish();
   screen::toast("Birthday removed");
}

struct BirthdayMarks;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   tags: Hook,
   description: "Save birthdays with a right click and see a cake next to people in your DM and member lists when the day comes",
   version: "1.0.3",
   author: "Velacord",
   warning: "Saves the user IDs and birthdays you enter, and who you already greeted today, on this PC",
   enabled: false,
)]
impl Plugin for BirthdayMarks {
   async fn start() -> Result<(), String> {
      let lists = [Which::Chats, Which::Members]
         .into_iter()
         .filter(|list| lists::powers(*list).mark)
         .filter_map(|list| {
            lists::rules(list)
               .inspect_err(|err| app::note(&format!("no list marks: {}", err.name())))
               .ok()
         })
         .collect::<Vec<_>>();
      if lists.is_empty() {
         app::note("this Discord build cannot label the DM or member list");
      }
      menus::add(
         Hook::Menu,
         On::Person,
         &Row::new("Set birthday", "Gift").asking(),
      )
      .offer("the menu of people stays without its row");
      let options = Options::load();
      STATE.with_borrow_mut(|state| {
         state.birthdays = load_birthdays();
         state.ahead = options.ahead.days();
         state.remind = options.remind;
         state.today = 0;
         state.lists = lists;
         state.shown.clear();
      });
      let round = ROUND.get() + 1;
      ROUND.set(round);
      app::later(Hook::Watch, round);
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      if tag != Hook::Watch {
         return;
      }
      while ROUND.get() == id {
         look().await;
         app::sleep(LOOK_EVERY_MS).await;
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.ahead = options.ahead.days();
         state.remind = options.remind;
      });
      publish();
   }

   fn row_fits(_tag: Hook, target: On, id: u64) -> bool {
      target == On::Person && app::me() != Some(id)
   }

   async fn row_chosen(_tag: Hook, _child: Option<u32>, target: On, id: u64) {
      if target != On::Person {
         return;
      }
      let name = its_name(id).await;
      if let Err(err) = show_editor(id, &name) {
         app::warn(&format!("opening the birthday dialog: {}", err.name()));
         screen::toast("The window for birthdays didn't open");
      }
   }

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Field, view::Touch::Typed(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(open) = editing {
                  open.draft = text;
               }
            });
         },
         (Hook::Field, view::Touch::Entered(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(open) = editing {
                  open.draft = text;
               }
            });
            finish_saving();
         },
         (Hook::Save, view::Touch::Pressed) => finish_saving(),
         (Hook::Remove, view::Touch::Pressed) => finish_removing(),
         (_, view::Touch::Closed) => {
            EDITING.take();
         },
         _ => {},
      }
   }
}
