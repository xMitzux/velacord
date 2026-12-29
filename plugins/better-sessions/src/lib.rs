use std::{
   cell::RefCell,
   collections::{
      BTreeMap,
      HashMap,
   },
};

use velacord_sdk::{
   Spot,
   Trouble,
   app,
   options::{
      self,
      Control,
      OptionRow,
   },
   rest,
   screen::{
      self,
      Shown,
   },
   store,
   view::{
      Align,
      Badge,
      Button,
      ButtonLook,
      Card,
      Gap,
      Input,
      InputLook,
      Lettering,
      Node,
      Part,
      Stack,
      Stat,
      Touch,
      Words,
   },
};

const NAMES_KEY: &str = "names";
const SEEN_KEY: &str = "seen";
const OPEN_KEY: &str = "openSessions";

const PAGE: u32 = 0;
const REFRESH: u32 = 1;
const INPUT_BASE: u32 = 1000;
const SAVE_BASE: u32 = 2000;
const CLEAR_BASE: u32 = 3000;

const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;

const MONTHS: [&str; 12] = [
   "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(velacord_sdk::FromJson)]
struct ClientInfo {
   location: Option<String>,
   os:       Option<String>,
   platform: Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct Session {
   id_hash:               String,
   approx_last_used_time: Option<String>,
   client_info:           Option<ClientInfo>,
}

#[derive(velacord_sdk::FromJson)]
struct Sessions {
   #[json(usual)]
   user_sessions: Vec<Session>,
}

struct Page {
   _mounted: Shown,
   _root:    Node,
   list:     Node,
   rows:     Vec<Node>,
   summary:  Node,
}

#[derive(Default)]
struct State {
   page:    Option<Page>,
   hashes:  Vec<String>,
   drafts:  HashMap<u32, String>,
   loading: bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
}

fn names() -> BTreeMap<String, String> {
   store::load::<BTreeMap<String, String>>(NAMES_KEY).unwrap_or_default()
}

fn seen() -> Vec<String> {
   store::load::<Vec<String>>(SEEN_KEY).unwrap_or_default()
}

fn stack(gap: Gap, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wraps: false,
   }
}

fn text(value: String, style: Lettering) -> Part {
   Part::Words(Words {
      text:      value,
      lettering: style,
      color:     None,
   })
}

fn button(label: &str, style: ButtonLook) -> Part {
   Part::Button(Button {
      label:    label.to_owned(),
      icon:     None,
      look:     style,
      active:   false,
      disabled: false,
   })
}

fn card(title: Option<&str>, accent: Option<u32>) -> Result<Node, Trouble> {
   Node::new(
      PAGE,
      &Part::Card(Card {
         title: title.map(str::to_owned),
         edge:  accent,
      }),
   )
   .or_else(|_| {
      let fallback = Node::new(PAGE, &Part::Column(stack(Gap::Small, Align::Stretch)))?;
      if let Some(title) = title {
         fallback.put(
            &Node::new(PAGE, &text(title.to_owned(), Lettering::Title))?,
            None,
         );
      }
      Ok(fallback)
   })
}

fn summary_stat(count: Option<usize>) -> Stat {
   Stat {
      label: "Signed-in devices".to_owned(),
      value: count.map_or_else(|| "\u{2014}".to_owned(), |count| count.to_string()),
      hint:  Some(count.map_or_else(|| "Loading devices…".to_owned(), summary_text)),
      color: Some(VIOLET),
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

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
   let before = usize::try_from(month - 1).unwrap_or(0);
   new_year(year) + month_lengths(year).iter().take(before).sum::<i64>() + day - 1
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

fn iso_millis(text: &str) -> Option<i64> {
   let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
   let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
   let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
   let days = days_from_civil(year, month, day);
   Some(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000)
}

fn civil(millis: i64) -> (i64, usize, i64, i64, i64) {
   let minutes = millis.div_euclid(60_000);
   let (year, month, day) = civil_from_days(minutes.div_euclid(1440));
   let clock = minutes.rem_euclid(1440);
   (year, month, day, clock / 60, clock % 60)
}

fn exact_time(iso: &str) -> Option<String> {
   let utc = iso_millis(iso)?;
   let offset = u64::try_from(utc)
      .ok()
      .and_then(app::utc_offset)
      .map_or(0, |seconds| i64::from(seconds) * 1000);
   let (year, month, day, hour, minute) = civil(utc + offset);
   Some(format!(
      "{day} {} {year}, {hour:02}:{minute:02}",
      MONTHS.get(month)?
   ))
}

fn device_name(info: Option<&ClientInfo>) -> String {
   let parts = info
      .map(|info| {
         [&info.os, &info.platform]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .cloned()
            .collect::<Vec<_>>()
      })
      .unwrap_or_default();
   if parts.is_empty() {
      "Unknown device".to_owned()
   } else {
      parts.join(" · ")
   }
}

fn session_row(
   index: u32,
   session: &Session,
   custom: Option<&String>,
   new: bool,
) -> Result<Node, Trouble> {
   let row = card(None, new.then_some(GREEN))?;
   let heading = Node::new(PAGE, &Part::Row(stack(Gap::Small, Align::Middle)))?;
   let detected = device_name(session.client_info.as_ref());
   let title = custom.cloned().unwrap_or_else(|| detected.clone());
   heading.put(&Node::new(PAGE, &text(title, Lettering::Title))?, None);
   if new {
      if let Ok(badge) = Node::new(
         PAGE,
         &Part::Badge(Badge {
            text:  "NEW".to_owned(),
            color: Some(GREEN),
         }),
      ) {
         heading.put(&badge, None);
      }
   }
   row.put(&heading, None);
   let location = session
      .client_info
      .as_ref()
      .and_then(|info| info.location.clone())
      .filter(|place| !place.is_empty())
      .unwrap_or_else(|| "Unknown location".to_owned());
   let detail = if custom.is_some() {
      format!("{detected} · {location}")
   } else {
      location
   };
   row.put(&Node::new(PAGE, &text(detail, Lettering::Quiet))?, None);
   let used = session
      .approx_last_used_time
      .as_deref()
      .and_then(exact_time)
      .map_or_else(
         || "Last active: unknown".to_owned(),
         |at| format!("Last active {at}"),
      );
   row.put(&Node::new(PAGE, &text(used, Lettering::Quiet))?, None);
   let controls = Node::new(PAGE, &Part::Row(stack(Gap::Small, Align::Middle)))?;
   controls.put(
      &Node::new(
         INPUT_BASE + index,
         &Part::Input(Input {
            text:       custom.cloned().unwrap_or_default(),
            hint:       "Custom name for this device".to_owned(),
            look:       InputLook::Normal,
            many_lines: false,
         }),
      )?,
      None,
   );
   controls.put(
      &Node::new(SAVE_BASE + index, &button("Save name", ButtonLook::Main))?,
      None,
   );
   if custom.is_some() {
      controls.put(
         &Node::new(
            CLEAR_BASE + index,
            &button("Remove custom name", ButtonLook::Second),
         )?,
         None,
      );
   }
   row.put(&Node::new(PAGE, &Part::Line)?, None);
   row.put(&controls, None);
   Ok(row)
}

fn summary_text(count: usize) -> String {
   match count {
      0 => "No devices are signed in".to_owned(),
      1 => "1 device is signed in to your account".to_owned(),
      many => format!("{many} devices are signed in to your account"),
   }
}

fn build_page() -> Result<Page, Trouble> {
   let root = Node::new(PAGE, &Part::Column(stack(Gap::Medium, Align::Stretch)))?;
   let overview = card(Some("Your devices"), Some(VIOLET))?;
   let header = Node::new(
      PAGE,
      &Part::Row(Stack {
         gap:   Gap::Medium,
         align: Align::Middle,
         wraps: true,
      }),
   )?;
   let summary = Node::new(PAGE, &Part::Stat(summary_stat(None)))
      .or_else(|_| Node::new(PAGE, &text("Loading devices…".to_owned(), Lettering::Label)))?;
   header.put(&summary, None);
   header.put(
      &Node::new(REFRESH, &button("Refresh", ButtonLook::Second))?,
      None,
   );
   overview.put(&header, None);
   overview.put(
      &Node::new(
         PAGE,
         &text(
            "Give a device a name you recognise. Names stay on this computer. New sign-in alerts come from the Session Notifier plugin."
               .to_owned(),
            Lettering::Quiet,
         ),
      )?,
      None,
   );
   root.put(&overview, None);
   let list = Node::new(PAGE, &Part::Column(stack(Gap::Medium, Align::Stretch)))?;
   root.put(&list, None);
   let mounted = screen::open_page("Devices", &root)?;
   Ok(Page {
      _mounted: mounted,
      _root: root,
      list,
      rows: Vec::new(),
      summary,
   })
}

async fn fetch_sessions() -> Result<Vec<Session>, &'static str> {
   let response = rest::get("/auth/sessions".to_owned())
      .await
      .map_err(|err| {
         match err {
            Trouble::NotReady => "Discord is still starting. Try again in a moment",
            _ => "Could not load your devices",
         }
      })?;
   match response.status {
      200 => {
         response
            .read::<Sessions>()
            .map(|sessions| sessions.user_sessions)
            .ok_or("Could not read your devices")
      },
      429 => Err("Discord asked to slow down. Try again in a minute"),
      _ => Err("Could not load your devices"),
   }
}

async fn reload(announce: bool) {
   if STATE.with_borrow(|state| state.loading) {
      return;
   }
   STATE.with_borrow_mut(|state| state.loading = true);
   let fetched = fetch_sessions().await;
   STATE.with_borrow_mut(|state| state.loading = false);
   let mut sessions = match fetched {
      Ok(sessions) => sessions,
      Err(reason) => {
         screen::toast(reason);
         return;
      },
   };
   sessions.sort_by(|left, right| right.approx_last_used_time.cmp(&left.approx_last_used_time));
   let custom = names();
   let mut known = seen();
   let first_visit = known.is_empty();
   let built = STATE.with_borrow_mut(|state| -> Result<(), Trouble> {
      let Some(page) = state.page.as_mut() else {
         return Ok(());
      };
      for row in page.rows.drain(..) {
         page.list.take(&row);
      }
      page
         .summary
         .change(&Part::Stat(summary_stat(Some(sessions.len()))))
         .or_else(|_| {
            page
               .summary
               .change(&text(summary_text(sessions.len()), Lettering::Label))
         })?;
      state.hashes.clear();
      state.drafts.clear();
      for (index, session) in sessions.iter().enumerate() {
         let index = u32::try_from(index).unwrap_or(u32::MAX - SAVE_BASE);
         let new = !first_visit && !known.contains(&session.id_hash);
         let row = session_row(index, session, custom.get(&session.id_hash), new)?;
         page.list.put(&row, None);
         page.rows.push(row);
         state.hashes.push(session.id_hash.clone());
      }
      Ok(())
   });
   if built.is_err() {
      screen::toast("Could not show your devices");
      return;
   }
   for session in &sessions {
      if !known.contains(&session.id_hash) {
         known.push(session.id_hash.clone());
      }
   }
   if store::save(SEEN_KEY, &known).is_err() {
      screen::toast("Could not remember which devices you have seen");
   }
   if announce {
      screen::toast("Device list refreshed");
   }
}

fn open() {
   let already = STATE.with_borrow(|state| state.page.is_some());
   if already {
      STATE.with_borrow_mut(|state| state.page = None);
   }
   match build_page() {
      Ok(page) => STATE.with_borrow_mut(|state| state.page = Some(page)),
      Err(_) => screen::toast("Could not open the devices page"),
   }
}

fn save_name(index: u32, name: Option<String>) {
   let Some(hash) = STATE.with_borrow(|state| state.hashes.get(index as usize).cloned()) else {
      screen::toast("That device is gone. Refresh the list");
      return;
   };
   let mut custom = names();
   let cleared = match name
      .map(|name| name.trim().to_owned())
      .filter(|name| !name.is_empty())
   {
      Some(name) => {
         custom.insert(hash, name);
         false
      },
      None => {
         custom.remove(&hash);
         true
      },
   };
   if store::save(NAMES_KEY, &custom).is_err() {
      screen::toast("Could not save the name");
      return;
   }
   screen::toast(if cleared {
      "Custom name removed"
   } else {
      "Name saved"
   });
}

struct BetterSessions;

#[velacord_sdk::plugin(
   description: "Shows exact times for your logged-in devices and lets you give each one your own name",
   version: "1.1.2",
   author: "Velacord",
   warning: "Keeps the names you give your devices and which logins you have seen on this PC",
)]
impl Plugin for BetterSessions {
   async fn start() -> Result<(), String> {
      options::show(&[OptionRow {
         key:     OPEN_KEY.to_owned(),
         title:   "Open devices page".to_owned(),
         about:   Some("See every device signed in to your account".to_owned()),
         control: Control::Button(None),
      }]);
      Ok(())
   }

   async fn pressed(key: String) {
      if key == OPEN_KEY {
         open();
         reload(false).await;
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE, Touch::Closed) => STATE.with_borrow_mut(|state| state.page = None),
         (REFRESH, Touch::Pressed) => reload(true).await,
         (tag, Touch::Typed(value)) if (INPUT_BASE..SAVE_BASE).contains(&tag) => {
            STATE.with_borrow_mut(|state| state.drafts.insert(tag - INPUT_BASE, value));
         },
         (tag, Touch::Entered(value)) if (INPUT_BASE..SAVE_BASE).contains(&tag) => {
            save_name(tag - INPUT_BASE, Some(value));
            reload(false).await;
         },
         (tag, Touch::Pressed) if (SAVE_BASE..CLEAR_BASE).contains(&tag) => {
            let index = tag - SAVE_BASE;
            let draft = STATE.with_borrow(|state| state.drafts.get(&index).cloned());
            match draft {
               Some(draft) => {
                  save_name(index, Some(draft));
                  reload(false).await;
               },
               None => screen::toast("Type a name first"),
            }
         },
         (tag, Touch::Pressed) if tag >= CLEAR_BASE => {
            save_name(tag - CLEAR_BASE, None);
            reload(false).await;
         },
         _ => {},
      }
   }
}
