use std::{
   cell::{
      Cell as Counter,
      RefCell,
   },
   collections::BTreeMap,
};

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   Trouble,
   app,
   lists::{
      self,
      Label,
      RuleSet,
      Which,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   past::{
      self,
      Cell,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Note,
      Shown,
   },
   store,
   view::{
      self,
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

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Offers)]
enum Ahead {
   #[offer(value = "0", label = "Only on the day")]
   OnTheDay,
   #[default]
   #[offer(value = "3", label = "Up to 3 days before")]
   ThreeDays,
   #[offer(value = "7", label = "Up to 7 days before")]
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

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "ahead",
      title = "Show the cake",
      about = "How many days before a birthday the cake appears",
      usual = Ahead::ThreeDays
   )]
   ahead:  Ahead,
   #[option(
      key = "remind",
      title = "Remind me on the day",
      about = "Send one notification on each birthday",
      usual = true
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
   _mounted: Shown,
}

#[derive(Default)]
struct State {
   birthdays: BTreeMap<u64, Birthday>,
   ahead:     i64,
   remind:    bool,
   today:     i64,
   lists:     Vec<RuleSet>,
   menu:      Option<Entry>,
   shown:     Vec<(u64, String)>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static EDITING: RefCell<Option<Editing>> = const { RefCell::new(None) };
   static ROUND: Counter<u64> = const { Counter::new(0) };
}

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
   let before = usize::try_from(month - 1).unwrap_or(0);
   new_year(year) + month_lengths(year).iter().take(before).sum::<i64>() + day - 1
}

fn year_of(days: i64) -> i64 {
   let guess = 1970 + (days * 400).div_euclid(146_097);
   guess + i64::from(new_year(guess + 1) <= days) - i64::from(new_year(guess) > days)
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
   let at = app::clock();
   let offset_ms = app::utc_offset(at).map_or(0, |seconds| i64::from(seconds) * 1000);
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
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn name_of(user: u64) -> String {
   let query = "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), \
                json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1";
   match past::ask(query.to_owned(), vec![format!("{user:020}")]).await {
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
         app::warn(&format!("reading a name: {err}"));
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
      screen::notify(&Note::new(
         "Birthday today 🎂",
         &format!("It's {name}'s birthday today"),
      ));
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

fn node(tag: Hook, component: &Part) -> Result<Node, Trouble> {
   Node::new(tag.into(), component)
}

fn button(tag: Hook, label: &str, style: ButtonLook) -> Result<Node, Trouble> {
   node(
      tag,
      &Part::Button(Button {
         label:    label.to_owned(),
         icon:     None,
         look:     style,
         active:   false,
         disabled: false,
      }),
   )
}

fn open_editor(user: u64, name: &str) -> Result<(), Trouble> {
   let current = STATE.with_borrow(|state| state.birthdays.get(&user).copied());
   let initial = current.map(written).unwrap_or_default();
   let stack = |align| {
      Stack {
         gap: Gap::Small,
         align,
         wraps: false,
      }
   };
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
   if days_until(local_today(), birthday) == 0 {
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
      let menu = menus::add(Hook::Menu, On::Person, &Row {
         face:       Choice {
            label:  "Set birthday".to_owned(),
            icon:   Some(Icon::Named("Gift".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .inspect_err(|err| app::note(&format!("no user menu row: {}", err.name())))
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
      let name = name_of(id).await;
      if let Err(err) = open_editor(id, &name) {
         app::warn(&format!("opening the birthday dialog: {}", err.name()));
         screen::toast("Could not open the birthday window");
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
