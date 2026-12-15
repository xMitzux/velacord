use std::{
   cell::{
      Cell as Counter,
      RefCell,
   },
   collections::BTreeMap,
};

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use velacord::plugin::{
   host::{
      current_user,
      defer,
      local_offset,
      now,
      sleep,
   },
   json::Value,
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
   storage,
   stores::{
      Cell,
      sql,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Align,
      Button,
      ButtonStyle,
      Choice,
      Component,
      Dialog,
      DialogSize,
      Input,
      InputStyle,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Space,
      Stack,
      UiError,
      add_menu_action,
      notify,
      open_dialog,
      toast,
   },
};

const BIRTHDAYS: &str = "birthdays";
const GREETED: &str = "greeted";
const LOOK_EVERY_MS: u32 = 60_000;
const DAY_MS: i64 = 86_400_000;
const CAKE_PINK: u32 = 0xFFEB_459E;
const MONTHS: [&str; 12] = [
   "January",
   "February",
   "March",
   "April",
   "May",
   "June",
   "July",
   "August",
   "September",
   "October",
   "November",
   "December",
];

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Ahead {
   #[choice(value = "0", label = "Only on the day")]
   OnTheDay,
   #[default]
   #[choice(value = "3", label = "Up to 3 days before")]
   ThreeDays,
   #[choice(value = "7", label = "Up to 7 days before")]
   Week,
}

impl Ahead {
   const fn days(self) -> i64 {
      match self {
         Self::OnTheDay => 0,
         Self::ThreeDays => 3,
         Self::Week => 7,
      }
   }
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "ahead",
      title = "Show the cake",
      description = "How many days before a birthday the cake appears",
      default = Ahead::ThreeDays
   )]
   ahead:  Ahead,
   #[setting(
      key = "remind",
      title = "Remind me on the day",
      description = "Send one notification on each birthday",
      default = true
   )]
   remind: bool,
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
   _mounted: Mounted,
}

#[derive(Default)]
struct State {
   birthdays: BTreeMap<u64, Birthday>,
   ahead:     i64,
   remind:    bool,
   today:     i64,
   lists:     Vec<Rules>,
   menu:      Option<Action>,
   shown:     Vec<(u64, String)>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static EDITING: RefCell<Option<Editing>> = const { RefCell::new(None) };
   static ROUND: Counter<u64> = const { Counter::new(0) };
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
   let year = if month <= 2 { year - 1 } else { year };
   let era = year.div_euclid(400);
   let year_of_era = year - era * 400;
   let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
   let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
   era * 146_097 + day_of_era - 719_468
}

fn year_of(days: i64) -> i64 {
   let shifted = days + 719_468;
   let era = shifted.div_euclid(146_097);
   let day_of_era = shifted - era * 146_097;
   let year_of_era =
      (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
   let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
   let month_index = (5 * day_of_year + 2) / 153;
   let year = year_of_era + era * 400;
   if month_index >= 10 { year + 1 } else { year }
}

const fn leap(year: i64) -> bool {
   year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

const fn longest_day(month: i64) -> i64 {
   match month {
      2 => 29,
      4 | 6 | 9 | 11 => 30,
      _ => 31,
   }
}

fn local_today() -> i64 {
   let at = now();
   let offset_ms = local_offset(at).map_or(0, |seconds| i64::from(seconds) * 1000);
   (i64::try_from(at).unwrap_or(i64::MAX) + offset_ms).div_euclid(DAY_MS)
}

fn day_in(year: i64, birthday: Birthday) -> i64 {
   let day = if birthday.month == 2 && birthday.day == 29 && !leap(year) {
      28
   } else {
      birthday.day
   };
   days_from_civil(year, birthday.month, day)
}

fn days_until(today: i64, birthday: Birthday) -> i64 {
   let year = year_of(today);
   let this_year = day_in(year, birthday);
   if this_year >= today {
      this_year - today
   } else {
      day_in(year + 1, birthday) - today
   }
}

fn parse_day(text: &str) -> Option<Birthday> {
   let mut numbers = text
      .split(|letter: char| !letter.is_ascii_digit())
      .filter(|part| !part.is_empty())
      .map(str::parse::<i64>);
   let day = numbers.next()?.ok()?;
   let month = numbers.next()?.ok()?;
   ((1..=12).contains(&month) && (1..=longest_day(month)).contains(&day))
      .then_some(Birthday { day, month })
}

fn spoken(birthday: Birthday) -> String {
   let month = usize::try_from(birthday.month - 1)
      .ok()
      .and_then(|index| MONTHS.get(index))
      .copied()
      .unwrap_or("");
   format!("{} {month}", birthday.day)
}

fn written(birthday: Birthday) -> String {
   format!("{:02}.{:02}", birthday.day, birthday.month)
}

fn load_birthdays() -> BTreeMap<u64, Birthday> {
   storage::get(BIRTHDAYS)
      .and_then(|text| Value::parse(&text))
      .map(|saved| {
         saved
            .entries()
            .into_iter()
            .filter_map(|(user, day)| Some((user.parse().ok()?, parse_day(&day.text()?)?)))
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
   match storage::set(BIRTHDAYS, &format!("{{{body}}}")) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("saving birthdays: {}", err.name()));
         false
      },
   }
}

fn greeted_today(today: i64) -> Vec<u64> {
   let Some(saved) = storage::get(GREETED).and_then(|text| Value::parse(&text)) else {
      return Vec::new();
   };
   if saved.get("day").and_then(|day| day.integer()) != Some(today) {
      return Vec::new();
   }
   saved
      .get("people")
      .map(|people| {
         people
            .items()
            .iter()
            .filter_map(|user| user.text()?.parse().ok())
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
   if let Err(err) = storage::set(GREETED, &format!("{{\"day\":{today},\"people\":[{list}]}}")) {
      write(Level::Warn, &format!("saving birthday reminders: {}", err.name()));
   }
}

fn mark_greeted(user: u64) {
   let today = local_today();
   let mut people = greeted_today(today);
   if !people.contains(&user) {
      people.push(user);
      remember_greeted(today, &people);
   }
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn name_of(user: u64) -> String {
   let query = "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), \
                json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1";
   match sql(query.to_owned(), vec![format!("{user:020}")]).await {
      Ok(rows) => {
         rows
            .rows
            .first()
            .and_then(|row| {
               cell_text(row.first())
                  .filter(|name| !name.trim().is_empty())
                  .or_else(|| cell_text(row.get(1)))
            })
            .unwrap_or_else(|| "Someone you saved".to_owned())
      },
      Err(err) => {
         write(Level::Warn, &format!("reading a name: {err}"));
         "Someone you saved".to_owned()
      },
   }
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
      let today = local_today();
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
            Marked {
               id:   *user,
               mark: Mark {
                  text:  text.clone(),
                  color: Some(CAKE_PINK),
               },
            }
         })
         .collect::<Vec<_>>();
      let mut all_shown = true;
      for rules in &state.lists {
         if let Err(err) = rules.mark(&marks) {
            write(Level::Warn, &format!("showing birthdays: {}", err.name()));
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
   let today = local_today();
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
      let name = name_of(user).await;
      notify("Birthday today 🎂", Some(&format!("It's {name}'s birthday today")), false);
   }
}

async fn look() {
   let today = local_today();
   let changed = STATE.with_borrow_mut(|state| std::mem::replace(&mut state.today, today) != today);
   if changed {
      publish();
      greet().await;
   }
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

fn open_editor(user: u64, name: &str) -> Result<(), UiError> {
   let current = STATE.with_borrow(|state| state.birthdays.get(&user).copied());
   let initial = current.map(written).unwrap_or_default();
   let stack = |align| {
      Stack {
         gap: Space::Sm,
         align,
         wrap: false,
      }
   };
   let root = node(Hook::Part, &Component::Column(stack(Align::Stretch)))?;
   let field = node(Hook::Field, &Component::Input(Input {
      initial:     initial.clone(),
      placeholder: "Day and month, like 24.12".to_owned(),
      style:       InputStyle::Plain,
      multiline:   false,
   }))?;
   root.insert(&field, None);
   let footer = node(Hook::Part, &Component::Row(stack(Align::End)))?;
   let mut nodes = Vec::new();
   if current.is_some() {
      let remove = button(Hook::Remove, "Remove birthday", ButtonStyle::Danger)?;
      footer.insert(&remove, None);
      nodes.push(remove);
   }
   let save = button(Hook::Save, "Save birthday", ButtonStyle::Primary)?;
   footer.insert(&save, None);
   nodes.push(save);
   let mounted = open_dialog(
      &Dialog {
         title:    "Set birthday".to_owned(),
         subtitle: Some(format!("{name} · Only you see this. The year is not needed.")),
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
      toast("Type the day and month like 24.12");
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
      toast("Could not save the birthday, please try again");
      return;
   }
   if days_until(local_today(), birthday) == 0 {
      mark_greeted(user);
   }
   publish();
   toast(&format!("Birthday saved: {}", spoken(birthday)));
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
      toast("Could not remove the birthday, please try again");
      return;
   }
   publish();
   toast("Birthday removed");
}

struct BirthdayMarks;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Save birthdays with a right click and see a cake next to people in your DM and member lists when the day comes",
   version: "1.0.2",
   author: "Velacord",
   warning: "Saves the user IDs and birthdays you enter, and who you already greeted today, on this PC",
   enabled: false,
)]
impl Plugin for BirthdayMarks {
   async fn init() -> Result<(), String> {
      let lists = [SideList::DirectMessages, SideList::Members]
         .into_iter()
         .filter(|list| abilities(*list).mark)
         .filter_map(|list| {
            rules_for(list)
               .inspect_err(|err| write(Level::Info, &format!("no list marks: {}", err.name())))
               .ok()
         })
         .collect::<Vec<_>>();
      if lists.is_empty() {
         write(Level::Info, "this Discord build cannot label the DM or member list");
      }
      let menu = add_menu_action(Hook::Menu.into(), MenuTarget::User, &MenuAction {
         row:         Choice {
            label:  "Set birthday".to_owned(),
            icon:   Some(Icon::Mana("Gift".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .inspect_err(|err| write(Level::Info, &format!("no user menu row: {}", err.name())))
      .ok();
      let options = Options::load();
      STATE.with_borrow_mut(|state| {
         state.birthdays = load_birthdays();
         state.ahead = options.ahead.days();
         state.remind = options.remind;
         state.today = 0;
         state.lists = lists;
         state.menu = menu;
         state.shown.clear();
      });
      let round = ROUND.get() + 1;
      ROUND.set(round);
      defer(Hook::Watch.into(), round);
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag != Hook::Watch {
         return;
      }
      while ROUND.get() == id {
         look().await;
         sleep(LOOK_EVERY_MS).await;
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.ahead = options.ahead.days();
         state.remind = options.remind;
      });
      publish();
   }

   fn menu_action_visible(_tag: Hook, target: MenuTarget, id: u64) -> bool {
      target == MenuTarget::User && current_user() != Some(id)
   }

   async fn menu_action(_tag: Hook, _child: Option<u32>, target: MenuTarget, id: u64) {
      if target != MenuTarget::User {
         return;
      }
      let name = name_of(id).await;
      if let Err(err) = open_editor(id, &name) {
         write(Level::Warn, &format!("opening the birthday dialog: {}", err.name()));
         toast("Could not open the birthday window");
      }
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      match (tag, event) {
         (Hook::Field, UiEvent::Input(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(open) = editing {
                  open.draft = text;
               }
            });
         },
         (Hook::Field, UiEvent::Submit(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(open) = editing {
                  open.draft = text;
               }
            });
            finish_saving();
         },
         (Hook::Save, UiEvent::Press) => finish_saving(),
         (Hook::Remove, UiEvent::Press) => finish_removing(),
         (_, UiEvent::Dismissed) => {
            EDITING.take();
         },
         _ => {},
      }
   }
}
