use std::{
   cell::RefCell,
   collections::{
      BTreeMap,
      HashMap,
   },
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   discord::{
      RequestError,
      get,
   },
   host::local_offset,
   settings::{
      Kind,
      Spec,
      define,
   },
   storage,
   types::Place,
   ui::{
      Align,
      Badge,
      Button,
      ButtonStyle,
      Card,
      Component,
      Input,
      InputStyle,
      Mounted,
      Node,
      Space,
      Stack,
      Stat,
      Text,
      TextStyle,
      UiError,
      open_page,
      toast,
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
   os:       Option<String>,
   platform: Option<String>,
   location: Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct Session {
   id_hash:              String,
   approx_last_used_time: Option<String>,
   client_info:          Option<ClientInfo>,
}

#[derive(velacord_sdk::FromJson)]
struct Sessions {
   #[json(default)]
   user_sessions: Vec<Session>,
}

struct Page {
   _mounted: Mounted,
   _root:    Node,
   list:     Node,
   rows:     Vec<Node>,
   summary:  Node,
}

#[derive(Default)]
struct State {
   page:     Option<Page>,
   hashes:   Vec<String>,
   drafts:   HashMap<u32, String>,
   loading:  bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
}

fn names() -> BTreeMap<String, String> {
   storage::get(NAMES_KEY)
      .and_then(|json| BTreeMap::<String, String>::parse(&json))
      .unwrap_or_default()
}

fn seen() -> Vec<String> {
   storage::get(SEEN_KEY)
      .and_then(|json| Vec::<String>::parse(&json))
      .unwrap_or_default()
}

fn stack(gap: Space, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wrap: false,
   }
}

fn text(value: String, style: TextStyle) -> Component {
   Component::Text(Text {
      value,
      style,
      color: None,
   })
}

fn button(label: &str, style: ButtonStyle) -> Component {
   Component::Button(Button {
      label: label.to_owned(),
      icon: None,
      style,
      active: false,
      disabled: false,
   })
}

fn card(title: Option<&str>, accent: Option<u32>) -> Result<Node, UiError> {
   Node::create_card(PAGE, &Card {
      title: title.map(str::to_owned),
      accent,
   })
   .or_else(|_| {
      let fallback = Node::create(PAGE, &Component::Column(stack(Space::Sm, Align::Stretch)))?;
      if let Some(title) = title {
         fallback.insert(&Node::create(PAGE, &text(title.to_owned(), TextStyle::Heading))?, None);
      }
      Ok(fallback)
   })
}

fn summary_stat(count: Option<usize>) -> Stat {
   Stat {
      label:  "Signed-in devices".to_owned(),
      value:  count.map_or_else(|| "\u{2014}".to_owned(), |count| count.to_string()),
      hint:   Some(count.map_or_else(|| "Loading devices…".to_owned(), summary_text)),
      accent: Some(VIOLET),
   }
}

fn iso_millis(text: &str) -> Option<i64> {
   let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
   let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
   let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
   let shifted_year = if month <= 2 { year - 1 } else { year };
   let era = shifted_year.div_euclid(400);
   let year_of_era = shifted_year - era * 400;
   let month_index = (month + 9) % 12;
   let day_of_year = (153 * month_index + 2) / 5 + day - 1;
   let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
   let days = era * 146_097 + day_of_era - 719_468;
   Some(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000)
}

fn civil(millis: i64) -> (i64, usize, i64, i64, i64) {
   let total_minutes = millis.div_euclid(60_000);
   let days = total_minutes.div_euclid(1440);
   let minute_of_day = total_minutes.rem_euclid(1440);
   let shifted = days + 719_468;
   let era = shifted.div_euclid(146_097);
   let day_of_era = shifted - era * 146_097;
   let year_of_era =
      (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
   let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
   let month_index = (5 * day_of_year + 2) / 153;
   let day = day_of_year - (153 * month_index + 2) / 5 + 1;
   let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
   let year = year_of_era + era * 400 + i64::from(month <= 2);
   (
      year,
      usize::try_from(month - 1).unwrap_or(0),
      day,
      minute_of_day / 60,
      minute_of_day % 60,
   )
}

fn exact_time(iso: &str) -> Option<String> {
   let utc = iso_millis(iso)?;
   let offset = u64::try_from(utc)
      .ok()
      .and_then(local_offset)
      .map_or(0, |seconds| i64::from(seconds) * 1000);
   let (year, month, day, hour, minute) = civil(utc + offset);
   Some(format!("{day} {} {year}, {hour:02}:{minute:02}", MONTHS.get(month)?))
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
   if parts.is_empty() { "Unknown device".to_owned() } else { parts.join(" · ") }
}

fn session_row(index: u32, session: &Session, custom: Option<&String>, new: bool) -> Result<Node, UiError> {
   let row = card(None, new.then_some(GREEN))?;
   let heading = Node::create(PAGE, &Component::Row(stack(Space::Sm, Align::Center)))?;
   let detected = device_name(session.client_info.as_ref());
   let title = custom.cloned().unwrap_or_else(|| detected.clone());
   heading.insert(&Node::create(PAGE, &text(title, TextStyle::Heading))?, None);
   if new {
      if let Ok(badge) = Node::create_badge(PAGE, &Badge {
         text:  "NEW".to_owned(),
         color: Some(GREEN),
      }) {
         heading.insert(&badge, None);
      }
   }
   row.insert(&heading, None);
   let location = session
      .client_info
      .as_ref()
      .and_then(|info| info.location.clone())
      .filter(|place| !place.is_empty())
      .unwrap_or_else(|| "Unknown location".to_owned());
   let detail = if custom.is_some() { format!("{detected} · {location}") } else { location };
   row.insert(&Node::create(PAGE, &text(detail, TextStyle::Muted))?, None);
   let used = session
      .approx_last_used_time
      .as_deref()
      .and_then(exact_time)
      .map_or_else(|| "Last active: unknown".to_owned(), |at| format!("Last active {at}"));
   row.insert(&Node::create(PAGE, &text(used, TextStyle::Muted))?, None);
   let controls = Node::create(PAGE, &Component::Row(stack(Space::Sm, Align::Center)))?;
   controls.insert(
      &Node::create(INPUT_BASE + index, &Component::Input(Input {
         initial:     custom.cloned().unwrap_or_default(),
         placeholder: "Custom name for this device".to_owned(),
         style:       InputStyle::Plain,
         multiline:   false,
      }))?,
      None,
   );
   controls.insert(
      &Node::create(SAVE_BASE + index, &button("Save name", ButtonStyle::Primary))?,
      None,
   );
   if custom.is_some() {
      controls.insert(
         &Node::create(CLEAR_BASE + index, &button("Remove custom name", ButtonStyle::Secondary))?,
         None,
      );
   }
   row.insert(&Node::create(PAGE, &Component::Divider)?, None);
   row.insert(&controls, None);
   Ok(row)
}

fn summary_text(count: usize) -> String {
   match count {
      0 => "No devices are signed in".to_owned(),
      1 => "1 device is signed in to your account".to_owned(),
      many => format!("{many} devices are signed in to your account"),
   }
}

fn build_page() -> Result<Page, UiError> {
   let root = Node::create(PAGE, &Component::Column(stack(Space::Md, Align::Stretch)))?;
   let overview = card(Some("Your devices"), Some(VIOLET))?;
   let header = Node::create(PAGE, &Component::Row(Stack {
      gap:   Space::Md,
      align: Align::Center,
      wrap:  true,
   }))?;
   let summary = Node::create_stat(PAGE, &summary_stat(None))
      .or_else(|_| Node::create(PAGE, &text("Loading devices…".to_owned(), TextStyle::Label)))?;
   header.insert(&summary, None);
   header.insert(&Node::create(REFRESH, &button("Refresh", ButtonStyle::Secondary))?, None);
   overview.insert(&header, None);
   overview.insert(
      &Node::create(
         PAGE,
         &text(
            "Give a device a name you recognise. Names stay on this computer. New sign-in alerts come from the Session Notifier plugin."
               .to_owned(),
            TextStyle::Muted,
         ),
      )?,
      None,
   );
   root.insert(&overview, None);
   let list = Node::create(PAGE, &Component::Column(stack(Space::Md, Align::Stretch)))?;
   root.insert(&list, None);
   let mounted = open_page("Devices", &root)?;
   Ok(Page {
      _mounted: mounted,
      _root: root,
      list,
      rows: Vec::new(),
      summary,
   })
}

async fn fetch_sessions() -> Result<Vec<Session>, &'static str> {
   let response = get("/auth/sessions".to_owned()).await.map_err(|err| {
      match err {
         RequestError::NoSessionYet => "Discord is still starting. Try again in a moment",
         _ => "Could not load your devices",
      }
   })?;
   match response.status {
      200 => {
         Sessions::parse(&response.body)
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
         toast(reason);
         return;
      },
   };
   sessions.sort_by(|left, right| right.approx_last_used_time.cmp(&left.approx_last_used_time));
   let custom = names();
   let mut known = seen();
   let first_visit = known.is_empty();
   let built = STATE.with_borrow_mut(|state| -> Result<(), UiError> {
      let Some(page) = state.page.as_mut() else {
         return Ok(());
      };
      for row in page.rows.drain(..) {
         page.list.remove(&row);
      }
      page
         .summary
         .update_stat(&summary_stat(Some(sessions.len())))
         .or_else(|_| page.summary.update(&text(summary_text(sessions.len()), TextStyle::Label)))?;
      state.hashes.clear();
      state.drafts.clear();
      for (index, session) in sessions.iter().enumerate() {
         let index = u32::try_from(index).unwrap_or(u32::MAX - SAVE_BASE);
         let new = !first_visit && !known.contains(&session.id_hash);
         let row = session_row(index, session, custom.get(&session.id_hash), new)?;
         page.list.insert(&row, None);
         page.rows.push(row);
         state.hashes.push(session.id_hash.clone());
      }
      Ok(())
   });
   if built.is_err() {
      toast("Could not show your devices");
      return;
   }
   for session in &sessions {
      if !known.contains(&session.id_hash) {
         known.push(session.id_hash.clone());
      }
   }
   if storage::set(SEEN_KEY, &known.to_json()).is_err() {
      toast("Could not remember which devices you have seen");
   }
   if announce {
      toast("Device list refreshed");
   }
}

fn open() {
   let already = STATE.with_borrow(|state| state.page.is_some());
   if already {
      STATE.with_borrow_mut(|state| state.page = None);
   }
   match build_page() {
      Ok(page) => STATE.with_borrow_mut(|state| state.page = Some(page)),
      Err(_) => toast("Could not open the devices page"),
   }
}

fn save_name(index: u32, name: Option<String>) {
   let Some(hash) = STATE.with_borrow(|state| state.hashes.get(index as usize).cloned()) else {
      toast("That device is gone. Refresh the list");
      return;
   };
   let mut custom = names();
   let cleared = match name.map(|name| name.trim().to_owned()).filter(|name| !name.is_empty()) {
      Some(name) => {
         custom.insert(hash, name);
         false
      },
      None => {
         custom.remove(&hash);
         true
      },
   };
   if storage::set(NAMES_KEY, &custom.to_json()).is_err() {
      toast("Could not save the name");
      return;
   }
   toast(if cleared { "Custom name removed" } else { "Name saved" });
}

struct BetterSessions;

#[velacord_sdk::plugin(
   grants: [discord_read],
   description: "Shows exact times for your logged-in devices and lets you give each one your own name",
   version: "1.1.1",
   author: "Velacord",
   warning: "Keeps the names you give your devices and which logins you have seen on this PC",
)]
impl Plugin for BetterSessions {
   async fn init() -> Result<(), String> {
      define(&[Spec {
         key:         OPEN_KEY.to_owned(),
         title:       "Open devices page".to_owned(),
         description: Some("See every device signed in to your account".to_owned()),
         kind:        Kind::Button(None),
      }]);
      Ok(())
   }

   async fn setting_pressed(key: String) {
      if key == OPEN_KEY {
         open();
         reload(false).await;
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE, Event::Dismissed) => STATE.with_borrow_mut(|state| state.page = None),
         (REFRESH, Event::Press) => reload(true).await,
         (tag, Event::Input(value)) if (INPUT_BASE..SAVE_BASE).contains(&tag) => {
            STATE.with_borrow_mut(|state| state.drafts.insert(tag - INPUT_BASE, value));
         },
         (tag, Event::Submit(value)) if (INPUT_BASE..SAVE_BASE).contains(&tag) => {
            save_name(tag - INPUT_BASE, Some(value));
            reload(false).await;
         },
         (tag, Event::Press) if (SAVE_BASE..CLEAR_BASE).contains(&tag) => {
            let index = tag - SAVE_BASE;
            let draft = STATE.with_borrow(|state| state.drafts.get(&index).cloned());
            match draft {
               Some(draft) => {
                  save_name(index, Some(draft));
                  reload(false).await;
               },
               None => toast("Type a name first"),
            }
         },
         (tag, Event::Press) if tag >= CLEAR_BASE => {
            save_name(tag - CLEAR_BASE, None);
            reload(false).await;
         },
         _ => {},
      }
   }
}
