use velacord_sdk::{
   Spot,
   ToJson as _,
   app,
   build,
   clock,
   clock::{
      Date,
      Moment,
   },
   commands,
   commands::{
      Branch,
      Call,
      Field,
      Given,
      Slash,
      Takes,
      step,
   },
   marks,
   marks::{
      Drawing,
      Marker,
   },
   names,
   screen,
   screen::{
      Note,
      Shown,
   },
   store,
   view::{
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

const LOOP: u32 = 1;
const SECTION: u32 = 2;
const ROOT: u32 = 3;
const FIRST_LOOK_MS: u32 = 60_000;
const LOOK_EVERY_MS: u32 = 1_800_000;
const MOST_BIRTHDAYS: usize = 1000;
const BOOK_KEY: &str = "book";
const REMINDED_KEY: &str = "reminded";
const PINK: u32 = 0xEB_459E;
const PINK_TEXT: u32 = 0xFFEB_459E;
const MONTH_WORDS: [(&str, u32); 14] = [
   ("jan", 1),
   ("feb", 2),
   ("mar", 3),
   ("mär", 3),
   ("apr", 4),
   ("may", 5),
   ("mai", 5),
   ("jun", 6),
   ("jul", 7),
   ("aug", 8),
   ("sep", 9),
   ("oct", 10),
   ("okt", 10),
   ("nov", 11),
];
const MORE_MONTH_WORDS: [(&str, u32); 2] = [("dec", 12), ("dez", 12)];

velacord_sdk::options! {
   notify = switch(on),
      "Notify me on the day",
      "Sends a notification on the morning of a birthday you saved";

   day_before = switch(off),
      "Also remind me a day before",
      "Sends a second notification the day before, so there is time for a present";
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Birthday {
   user:  u64,
   month: u32,
   day:   u32,
   year:  u32,
}

#[derive(Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Reminded {
   day:    i64,
   today:  Vec<u64>,
   before: Vec<u64>,
}

struct Page {
   _mounted: Shown,
   _nodes:   Vec<Node>,
}

#[derive(Default)]
struct State {
   book:    Option<Vec<Birthday>>,
   options: Option<(bool, bool)>,
   section: Option<Marker>,
   page:    Option<Page>,
}

const LEAP_YEAR: i64 = 2000;

velacord_sdk::memory! {
   STATE: State;
}

fn with_book<T>(read: impl FnOnce(&mut Vec<Birthday>) -> T) -> T {
   STATE.with_borrow_mut(|state| {
      let book = state
         .book
         .get_or_insert_with(|| store::load::<Vec<Birthday>>(BOOK_KEY).unwrap_or_default());
      read(book)
   })
}

fn save_book() {
   let json = with_book(|book| book.to_json());
   if let Err(err) = store::write(BOOK_KEY, &json) {
      app::warn(&format!("birthday-book: not saved: {err:?}"));
   }
}

fn options() -> (bool, bool) {
   STATE.with_borrow_mut(|state| {
      *state.options.get_or_insert_with(|| {
         let options = Options::load();
         (options.notify, options.day_before)
      })
   })
}

fn days_in(month: u32, year: Option<i64>) -> i64 {
   clock::days_in(year.unwrap_or(LEAP_YEAR), i64::from(month))
}

fn month_from_word(word: &str) -> Option<u32> {
   let lower = word.to_lowercase();
   let start: String = lower.chars().take(3).collect();
   MONTH_WORDS
      .iter()
      .chain(MORE_MONTH_WORDS.iter())
      .find(|(prefix, _)| *prefix == start)
      .map(|(_, month)| *month)
}

fn parse_date(text: &str) -> Option<(u32, u32, u32)> {
   let cleaned = text.trim().trim_end_matches('.');
   let number = |part: &str| part.trim().parse::<u32>().ok();
   let (day, month, year) = if let Some((year, rest)) = cleaned.split_once('-')
      && year.len() == 4
   {
      let (month, day) = rest.split_once('-')?;
      (number(day)?, number(month)?, number(year)?)
   } else if cleaned.contains(['.', '/'])
      && cleaned
         .chars()
         .all(|letter| letter.is_ascii_digit() || matches!(letter, '.' | '/' | ' '))
   {
      let parts: Vec<&str> = cleaned
         .split(['.', '/'])
         .filter(|part| !part.trim().is_empty())
         .collect();
      let first = number(parts.first()?)?;
      let second = number(parts.get(1)?)?;
      let year = parts.get(2).map_or(Some(0), |part| number(part))?;
      if second > 12 && first <= 12 {
         (second, first, year)
      } else {
         (first, second, year)
      }
   } else {
      let words: Vec<&str> = cleaned
         .split([' ', ','])
         .filter(|word| !word.is_empty())
         .collect();
      let mut day = None;
      let mut month = None;
      let mut year = 0;
      for word in words {
         let digits = word.trim_end_matches(|letter: char| letter.is_alphabetic() || letter == '.');
         if let Some(value) = number(digits).filter(|_| !digits.is_empty()) {
            if value > 31 {
               year = value;
            } else if day.is_none() {
               day = Some(value);
            } else {
               year = value;
            }
         } else if let Some(found) = month_from_word(word) {
            month = Some(found);
         }
      }
      (day?, month?, year)
   };
   let this_year = u32::try_from(Moment::here(app::clock()).date().year).unwrap_or(2100);
   let year = match year {
      0 => 0,
      two_digits @ 1..=99 => {
         let current = this_year % 100;
         if two_digits > current {
            1900 + two_digits
         } else {
            2000 + two_digits
         }
      },
      full => full,
   };
   if !(1..=12).contains(&month) || year != 0 && !(1900..=this_year).contains(&year) {
      return None;
   }
   let known_year = (year != 0).then_some(i64::from(year));
   (1..=days_in(month, known_year))
      .contains(&i64::from(day))
      .then_some((day, month, year))
}

fn next_birthday(birthday: &Birthday, today: i64) -> (i64, Option<i64>) {
   let [year, month, day] = [birthday.year, birthday.month, birthday.day].map(i64::from);
   let next = Date::new(year, month, day).again(today);
   (next.number() - today, (year != 0).then(|| next.year - year))
}

fn date_text(birthday: &Birthday) -> String {
   let month = Date::new(0, i64::from(birthday.month), 1).month_name();
   if birthday.year == 0 {
      format!("{} {month}", birthday.day)
   } else {
      format!("{} {month} {}", birthday.day, birthday.year)
   }
}

fn when(in_days: i64) -> String {
   match in_days {
      0 => "today".to_owned(),
      1 => "tomorrow".to_owned(),
      days => format!("in {days} days"),
   }
}

fn upcoming_line(birthday: &Birthday, today: i64) -> String {
   let (in_days, turns) = next_birthday(birthday, today);
   match (in_days, turns) {
      (0, Some(turns)) => format!("Birthday today, turns {turns}"),
      (0, None) => "Birthday today".to_owned(),
      (days, Some(turns)) => format!("Turns {turns} {}", when(days)),
      (days, None) => format!("Next birthday {}", when(days)),
   }
}

async fn its_name(user: u64) -> String {
   let name = names::find_person(user).await;
   name.unwrap_or_else(|| format!("User {user}"))
}

fn refresh_section(user: Option<u64>) {
   STATE.with_borrow(|state| {
      if let Some(section) = state.section.as_ref() {
         section.refresh(user);
      }
   });
}

fn person_of(invocation: &Call) -> Option<u64> {
   invocation.given.iter().find_map(|argument| {
      match argument.1 {
         Given::Person(user) if argument.0 == "person" => Some(user),
         _ => None,
      }
   })
}

fn its_text(invocation: &Call, name: &str) -> Option<String> {
   invocation.given.iter().find_map(|argument| {
      match &argument.1 {
         Given::Text(text) if argument.0 == name => Some(text.clone()),
         _ => None,
      }
   })
}

async fn set(invocation: &Call) {
   let Some(user) = person_of(invocation) else {
      screen::toast("Pick the person whose birthday it is");
      return;
   };
   let Some((day, month, year)) = its_text(invocation, "date").and_then(|text| parse_date(&text))
   else {
      screen::toast("Write the date like 14.03, 14 March or 14.03.1999");
      return;
   };
   let entry = Birthday {
      user,
      month,
      day,
      year,
   };
   let result = with_book(|book| {
      if let Some(known) = book.iter_mut().find(|known| known.user == user) {
         *known = entry.clone();
         return Ok(());
      }
      if book.len() >= MOST_BIRTHDAYS {
         return Err(());
      }
      book.push(entry.clone());
      Ok(())
   });
   if result.is_err() {
      screen::toast("Your birthday book is full. Remove a birthday first");
      return;
   }
   save_book();
   let today = clock::day(app::clock());
   if next_birthday(&entry, today).0 == 0 {
      let mut reminded = load_reminded(today);
      if !reminded.today.contains(&user) {
         reminded.today.push(user);
         save_reminded(&reminded);
      }
   }
   refresh_section(Some(user));
   let name = its_name(user).await;
   screen::toast(&format!("Saved: {name}, {}", date_text(&entry)));
}

async fn remove(invocation: &Call) {
   let Some(user) = person_of(invocation) else {
      screen::toast("Pick the person to remove");
      return;
   };
   let removed = with_book(|book| {
      let before = book.len();
      book.retain(|known| known.user != user);
      before != book.len()
   });
   if removed {
      save_book();
      refresh_section(Some(user));
      screen::toast("Birthday removed");
   } else {
      screen::toast("That person has no saved birthday");
   }
}

fn load_reminded(today: i64) -> Reminded {
   store::load::<Reminded>(REMINDED_KEY)
      .filter(|reminded| reminded.day == today)
      .unwrap_or(Reminded {
         day:    today,
         today:  Vec::new(),
         before: Vec::new(),
      })
}

fn save_reminded(reminded: &Reminded) {
   if let Err(err) = store::save(REMINDED_KEY, reminded) {
      app::warn(&format!("birthday-book: reminders not saved: {err:?}"));
   }
}

async fn look_once() {
   let (notify_on_day, day_before) = options();
   if !notify_on_day && !day_before {
      return;
   }
   let today = clock::day(app::clock());
   let book = with_book(|book| book.clone());
   let mut reminded = load_reminded(today);
   let mut changed = false;
   for birthday in &book {
      let (in_days, turns) = next_birthday(birthday, today);
      if in_days == 0 && notify_on_day && !reminded.today.contains(&birthday.user) {
         reminded.today.push(birthday.user);
         changed = true;
         let name = its_name(birthday.user).await;
         let body = match turns {
            Some(turns) => format!("{name} turns {turns} today"),
            None => format!("It's {name}'s birthday today"),
         };
         screen::notify(&Note::new("Birthday", &body));
      } else if in_days == 1 && day_before && !reminded.before.contains(&birthday.user) {
         reminded.before.push(birthday.user);
         changed = true;
         let name = its_name(birthday.user).await;
         let body = match turns {
            Some(turns) => format!("{name} turns {turns} tomorrow"),
            None => format!("It's {name}'s birthday tomorrow"),
         };
         screen::notify(&Note::new("Birthday tomorrow", &body));
      }
   }
   if changed {
      save_reminded(&reminded);
   }
}

async fn list() {
   let today = clock::day(app::clock());
   let mut book = with_book(|book| book.clone());
   if book.is_empty() {
      screen::toast("No birthdays saved yet. Add one with /birthday set");
      return;
   }
   book.sort_by_key(|birthday| next_birthday(birthday, today).0);
   let mut names = Vec::with_capacity(book.len());
   for birthday in &book {
      names.push(its_name(birthday.user).await);
   }
   STATE.with_borrow_mut(|state| state.page = None);
   match show(&book, &names, today) {
      Some(page) => STATE.with_borrow_mut(|state| state.page = Some(page)),
      None => screen::toast("The birthday list could not be opened"),
   }
}

fn show(book: &[Birthday], names: &[String], today: i64) -> Option<Page> {
   let root = build::column(ROOT, Gap::Medium)?;
   let mut nodes = Vec::new();
   let this_month = book
      .iter()
      .filter(|birthday| next_birthday(birthday, today).0 < 31)
      .count();
   if let Some(row) = build::row(0, Gap::Medium) {
      build::add(
         &row,
         build::stat("Saved birthdays", &book.len().to_string(), None, None),
      );
      build::add(
         &row,
         build::stat(
            "In the next 30 days",
            &this_month.to_string(),
            None,
            Some(PINK),
         ),
      );
      if let Some(first) = book.first() {
         let (in_days, _) = next_birthday(first, today);
         build::add(
            &row,
            build::stat(
               "Next one",
               &when(in_days),
               names.first().map(String::as_str),
               Some(PINK),
            ),
         );
      }
      root.put(&row, None);
      nodes.push(row);
   }
   if let Some(card) = build::card(Some("Coming up"), Some(PINK)) {
      for (birthday, name) in book.iter().zip(names) {
         build::add(&card, build::text(name, Lettering::Label));
         build::add(
            &card,
            build::text(
               &format!(
                  "{} · {}",
                  date_text(birthday),
                  upcoming_line(birthday, today)
               ),
               Lettering::Quiet,
            ),
         );
      }
      root.put(&card, None);
      nodes.push(card);
   }
   build::add(
      &root,
      build::text(
         "Birthdays stay on this device. Change one with /birthday set, remove it with /birthday remove.",
         Lettering::Quiet,
      ),
   );
   let mounted = screen::open_page("Birthdays", &root)
      .inspect_err(|err| app::warn(&format!("birthday-book: page: {}", err.name())))
      .ok()?;
   nodes.push(root);
   Some(Page {
      _mounted: mounted,
      _nodes:   nodes,
   })
}

fn person_option(description: &str) -> Field {
   Field::new(Takes::Person, "person", description).needed()
}

fn shape() -> Vec<Branch> {
   vec![
      step("set", "Save someone's birthday", [
         person_option("Whose birthday it is"),
         Field::text(
            "date",
            "Like 14.03, 14 March or 14.03.1999 (the year is optional)",
         )
         .needed()
         .up_to(40),
      ]),
      step("remove", "Forget someone's birthday", [person_option(
         "Whose birthday to forget",
      )]),
      step(
         "list",
         "Show all saved birthdays, the next one first",
         Vec::new(),
      ),
   ]
}

struct BirthdayBook;

#[velacord_sdk::plugin(
   options: Options,
   description: "Remembers your friends' birthdays on your device with /birthday, reminds you on the day and shows them on their profile",
   version: "1.0.3",
   author: "Velacord",
   warning: "Saves the user IDs and birthdays you enter, and which reminders were sent, on this PC",
   enabled: false,
)]
impl Plugin for BirthdayBook {
   async fn start() -> Result<(), String> {
      Slash::new("birthday", "Save, remove and list birthdays")
         .splits(shape())
         .needed(0u32)?;
      let section = marks::add_section(SECTION, "Birthday", 60)
         .inspect_err(|err| {
            app::note(&format!(
               "birthday-book: no profile section: {}",
               err.name()
            ))
         })
         .ok();
      STATE.with_borrow_mut(|state| {
         state.section = section;
      });
      app::later(LOOP, 0);
      Ok(())
   }

   async fn later(tag: u32, _id: u64) {
      if tag != LOOP {
         return;
      }
      app::sleep(FIRST_LOOK_MS).await;
      loop {
         look_once().await;
         app::sleep(LOOK_EVERY_MS).await;
      }
   }

   async fn run(_tag: u32, invocation: Call) -> commands::Answer {
      match invocation.path.last().map(String::as_str) {
         Some("set") => set(&invocation).await,
         Some("remove") => remove(&invocation).await,
         Some("list") => list().await,
         _ => screen::toast("Pick set, remove or list"),
      }
      commands::Answer::Nothing
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let birthday = with_book(|book| book.iter().find(|known| known.user == id).cloned())?;
      let today = clock::day(app::clock());
      let (in_days, _) = next_birthday(&birthday, today);
      Some(Drawing::words(
         format!(
            "{} · {}",
            date_text(&birthday),
            upcoming_line(&birthday, today)
         ),
         (in_days == 0).then_some(PINK_TEXT),
      ))
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if tag == ROOT && matches!(event, Touch::Closed) {
         STATE.with_borrow_mut(|state| state.page = None);
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.options = Some((options.notify, options.day_before)));
      screen::toast("Saved");
   }
}
