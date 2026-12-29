use std::cell::RefCell;

use velacord_sdk::{
   Message,
   Spot,
   Trouble,
   app,
   build,
   events::{
      self,
      Only,
   },
   marks::{
      self,
      Drawing,
      Place,
   },
   menus::{
      self,
      Choice,
      Menu,
      On,
      Row,
   },
   options::{
      self,
      Control,
      OptionRow,
      Switch,
   },
   past,
   screen::{
      self,
      Note,
      Shown,
      Slot,
   },
   store,
   view::{
      self,
      Align,
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Part,
      Stack,
   },
};

const REPORT_KEY: &str = "report";
const FIRST_CHECK_MS: u32 = 20_000;
const DAY_MS: i64 = 86_400_000;
const MONTHS: [&str; 12] = [
   "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const OPEN: &str = "open";
const CHECK_NOW: &str = "checkNow";
const FIXED_TOO: &str = "fixedToo";
const NOTIFY_PROBLEMS: &str = "notifyProblems";
const PROBE_TAG: u32 = 900;
const PAGE_ROOT: u32 = 10;
const COPY_REPORT: u32 = 11;
const RECHECK: u32 = 12;
const RED: u32 = 0xED_4245;
const GREEN: u32 = 0x57_F287;

const SLOTS: [(Slot, &str); 5] = [
   (Slot::ComposerActions, "Buttons in the message box"),
   (Slot::AccountActions, "Buttons next to your mic"),
   (Slot::HeaderActions, "Buttons in the chat header"),
   (Slot::ServerList, "Server list"),
   (Slot::GifPicker, "GIF picker"),
];

const DECORATIONS: [(Place, &str); 9] = [
   (Place::MessageContent, "Extras under messages"),
   (Place::MessageContentMarkup, "Message formatting"),
   (Place::MessageHeader, "Message headers"),
   (Place::MessageText, "Message text"),
   (Place::MemberName, "Names in the member list"),
   (Place::AuthorName, "Names in chat"),
   (Place::ChannelStart, "Channel list icons"),
   (Place::ChannelEnd, "Channel list badges"),
   (Place::ServerTooltip, "Server tooltips"),
];

const EVENTS: [(&str, &str); 14] = [
   ("READY", "Starting up"),
   ("MESSAGE_CREATE", "New messages"),
   ("MESSAGE_UPDATE", "Edited messages"),
   ("MESSAGE_DELETE", "Deleted messages"),
   ("GUILD_CREATE", "Joined servers"),
   ("GUILD_MEMBER_UPDATE", "Member changes"),
   ("CHANNEL_CREATE", "New channels"),
   ("RELATIONSHIP_ADD", "Friend changes"),
   ("TYPING_START", "Typing"),
   ("VOICE_STATE_UPDATE", "Voice changes"),
   ("PRESENCE_UPDATE", "Online status"),
   ("MESSAGE_REACTION_ADD", "Reactions"),
   ("GUILD_ROLE_UPDATE", "Role changes"),
   ("USER_UPDATE", "Your account"),
];

#[derive(Clone, PartialEq, Eq, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Surface {
   id:     String,
   name:   String,
   status: String,
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Report {
   version:  String,
   checked:  u64,
   surfaces: Vec<Surface>,
}

const WORKS: &str = "works";
const MISSING: &str = "missing";
const ELSEWHERE: &str = "not on this device";

struct Page {
   _mounted: Shown,
   body:     Node,
   content:  Option<Node>,
}

thread_local! {
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static RUNNING: RefCell<bool> = const { RefCell::new(false) };
}

fn status_of<T>(result: Result<T, Trouble>) -> &'static str {
   match result {
      Ok(held) => {
         drop(held);
         WORKS
      },
      Err(Trouble::OtherSystem) => ELSEWHERE,
      Err(err) => {
         app::note(&format!("update-watcher: {}", err.name()));
         MISSING
      },
   }
}

fn surface(id: &str, name: &str, status: &str) -> Surface {
   Surface {
      id:     id.to_owned(),
      name:   name.to_owned(),
      status: status.to_owned(),
   }
}

fn empty_column() -> Result<Node, Trouble> {
   Node::new(
      PROBE_TAG,
      &Part::Column(Stack {
         gap:   Gap::None,
         align: Align::Start,
         wraps: false,
      }),
   )
}

fn hidden_row(label: &str) -> Row {
   Row {
      face:       Choice {
         label:  label.to_owned(),
         icon:   None,
         danger: false,
      },
      order:      -1000,
      asks_first: true,
      children:   Vec::new(),
   }
}

async fn probe() -> Vec<Surface> {
   let mut found = Vec::new();
   for (slot, name) in SLOTS {
      let status = status_of(empty_column().and_then(|node| {
         let mounted = screen::place(slot, &node)?;
         Ok((mounted, node))
      }));
      found.push(surface(&format!("slot:{}", slot.name()), name, status));
   }
   for (decoration, name) in DECORATIONS {
      found.push(surface(
         &format!("decoration:{}", decoration.name()),
         name,
         status_of(marks::add(PROBE_TAG, decoration, -1000)),
      ));
   }
   found.push(surface(
      "menu:message",
      "Message menu",
      status_of(menus::add(
         PROBE_TAG,
         Menu::Message,
         &hidden_row("Update check"),
      )),
   ));
   for (target, id, name) in [
      (On::Person, "menu:user", "User menu"),
      (On::Channel, "menu:channel", "Channel menu"),
      (On::Guild, "menu:server", "Server menu"),
   ] {
      found.push(surface(
         id,
         name,
         status_of(menus::add(PROBE_TAG, target, &hidden_row("Update check"))),
      ));
   }
   found.push(surface(
      "profile:section",
      "Profile sections",
      status_of(marks::add_section(PROBE_TAG, "Update check", -1000)),
   ));
   found.push(surface(
      "profile:tab",
      "Profile tabs",
      status_of(screen::add_tab(PROBE_TAG, "Update check", -1000)),
   ));
   let all = Only::ALL;
   for (event, name) in EVENTS {
      let status = match events::listen(PROBE_TAG, event, all) {
         Ok(subscription) => {
            drop(subscription);
            WORKS
         },
         Err(err) => {
            app::note(&format!("update-watcher: {event}: {err:?}"));
            MISSING
         },
      };
      found.push(surface(
         &format!("event:{event}"),
         &format!("Live updates: {}", name.to_lowercase()),
         status,
      ));
   }
   let cache = match past::ask("SELECT 1 FROM meta LIMIT 1".to_owned(), Vec::new()).await {
      Ok(_) => WORKS,
      Err(err) => {
         app::note(&format!("update-watcher: cache: {err}"));
         MISSING
      },
   };
   found.push(surface("cache", "Local message cache", cache));
   found
}

fn stored() -> Option<Report> {
   store::load::<Report>(REPORT_KEY)
}

fn listed(names: &[String]) -> String {
   match names.len() {
      0 => String::new(),
      1 => names[0].clone(),
      count => format!("{} and {}", names[..count - 1].join(", "), names[count - 1]),
   }
}

fn fixed_too() -> bool {
   switch_on(FIXED_TOO)
}

fn switch_on(key: &str) -> bool {
   match options::read(key) {
      options::Value::Switch(on) => on,
      _ => true,
   }
}

async fn check(announce: bool) {
   if RUNNING.replace(true) {
      return;
   }
   let fresh = Report {
      version:  app::version(),
      checked:  app::clock(),
      surfaces: probe().await,
   };
   if let Some(before) = stored() {
      let was = |id: &str| {
         before
            .surfaces
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.status.as_str())
      };
      let broke = fresh
         .surfaces
         .iter()
         .filter(|item| item.status == MISSING && was(&item.id) == Some(WORKS))
         .map(|item| item.name.clone())
         .collect::<Vec<_>>();
      let mended = fresh
         .surfaces
         .iter()
         .filter(|item| item.status == WORKS && was(&item.id) == Some(MISSING))
         .map(|item| item.name.clone())
         .collect::<Vec<_>>();
      if !broke.is_empty() && switch_on(NOTIFY_PROBLEMS) {
         screen::notify(
            &Note::new("A Discord update broke parts of Velacord", &format!(
               "Not found anymore: {}. Plugins that add things there may not work until Velacord is updated. The full report is in Update Watcher's settings.",
               listed(&broke)
            )).stay());
      }
      if !mended.is_empty() && fixed_too() {
         screen::notify(&Note::new(
            "Velacord works again",
            &format!("Found again: {}.", listed(&mended)),
         ));
      }
      if announce && broke.is_empty() && mended.is_empty() {
         screen::toast("Nothing changed since the last check");
      }
   } else if announce {
      screen::toast("First check done");
   }
   if let Err(err) = store::save(REPORT_KEY, &fresh) {
      app::warn(&format!("update-watcher: saving: {err:?}"));
   }
   RUNNING.set(false);
   refresh_page();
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

fn stamp(at: u64) -> String {
   let offset = i64::from(app::utc_offset(at).unwrap_or(0)) * 1000;
   let local = i64::try_from(at).unwrap_or(0) + offset;
   let (year, month, day) = civil_from_days(local.div_euclid(DAY_MS));
   let month_name = MONTHS.get(month).copied().unwrap_or("");
   let ms = local.rem_euclid(DAY_MS);
   format!(
      "{day} {month_name} {year}, {:02}:{:02}",
      ms / 3_600_000,
      ms / 60_000 % 60
   )
}

fn report_text(report: &Report) -> String {
   let mut lines = vec![
      format!(
         "Velacord {}, checked {}",
         report.version,
         stamp(report.checked)
      ),
      String::new(),
   ];
   for item in &report.surfaces {
      lines.push(format!("{}: {}", item.name, item.status));
   }
   lines.join("\n")
}

fn fill(content: &Node, report: Option<&Report>) {
   let Some(report) = report else {
      build::add(
         content,
         build::text(
            &format!(
               "Velacord {} \u{b7} The first check runs about 20 seconds after Discord starts.",
               app::version()
            ),
            Lettering::Quiet,
         ),
      );
      add_buttons(content, false);
      return;
   };
   build::add(
      content,
      build::text(
         &format!(
            "Velacord {} \u{b7} checked {}",
            report.version,
            stamp(report.checked)
         ),
         Lettering::Quiet,
      ),
   );
   let missing = report
      .surfaces
      .iter()
      .filter(|item| item.status == MISSING)
      .collect::<Vec<_>>();
   if missing.is_empty() {
      if let Some(card) = build::card(None, Some(GREEN)) {
         build::add(
            &card,
            build::text(
               "No problems found since Discord started.",
               Lettering::Normal,
            ),
         );
         content.put(&card, None);
      }
   } else {
      if let Some(card) = build::card(Some("Not found anymore"), Some(RED)) {
         for item in &missing {
            if let Some(line) = build::row(0, Gap::Small) {
               build::add(&line, build::text(&item.name, Lettering::Normal));
               build::add(&line, build::badge("Not found", RED));
               card.put(&line, None);
            }
         }
         content.put(&card, None);
      }
      build::add(
         content,
         build::text(
            "Plugins that add things there may not work until Velacord is updated. Fix: update \
             Velacord, then fully restart Discord. Still broken? Copy the report and share it.",
            Lettering::Quiet,
         ),
      );
   }
   add_buttons(content, true);
}

fn add_buttons(content: &Node, has_report: bool) {
   if let Some(buttons) = build::row(0, Gap::Small) {
      if has_report {
         build::add(
            &buttons,
            build::button(COPY_REPORT, "Copy report", ButtonLook::Main),
         );
      }
      build::add(
         &buttons,
         build::button(RECHECK, "Check again", ButtonLook::Second),
      );
      content.put(&buttons, None);
   }
}

fn refresh_page() {
   let report = stored();
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      let Some(content) = build::column(0, Gap::Medium) else {
         return;
      };
      fill(&content, report.as_ref());
      if let Some(old) = page.content.take() {
         page.body.take(&old);
      }
      page.body.put(&content, None);
      page.content = Some(content);
   });
}

fn open_report() {
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let body = build::scroll()?;
      root.put(&body, None);
      let mounted = screen::open_page("Update report", &root).ok()?;
      Some(Page {
         _mounted: mounted,
         body,
         content: None,
      })
   })();
   match opened {
      Some(page) => {
         PAGE.set(Some(page));
         refresh_page();
      },
      None => screen::toast("Couldn't open the update report"),
   }
}

fn define_settings() {
   options::show(&[
      OptionRow {
         key:     OPEN.to_owned(),
         title:   "Open update report".to_owned(),
         about:   Some("See which parts of Discord Velacord found at the last check.".to_owned()),
         control: Control::Button(None),
      },
      OptionRow {
         key:     CHECK_NOW.to_owned(),
         title:   "Check now".to_owned(),
         about:   Some("Look for the parts again without restarting Discord.".to_owned()),
         control: Control::Button(None),
      },
      OptionRow {
         key:     NOTIFY_PROBLEMS.to_owned(),
         title:   "Notify problems".to_owned(),
         about:   Some(
            "Show a notice when a part of Discord that Velacord hooks into breaks, e.g. after a \
             Discord update."
               .to_owned(),
         ),
         control: Control::Switch(Switch {
            on:    true,
            holds: None,
         }),
      },
      OptionRow {
         key:     FIXED_TOO.to_owned(),
         title:   "Tell me when things work again".to_owned(),
         about:   Some("Also notify you when a part that was missing is found again.".to_owned()),
         control: Control::Switch(Switch {
            on:    true,
            holds: None,
         }),
      },
   ]);
}

struct UpdateWatcher;

#[velacord_sdk::plugin(
   description: "Tells you after a Discord update when parts that Velacord plugins hook into went missing, with a report to copy",
   version: "1.1.3",
   author: "Velacord",
)]
impl Plugin for UpdateWatcher {
   async fn start() -> Result<(), String> {
      define_settings();
      app::later(0u32, 0);
      Ok(())
   }

   async fn later(_tag: u32, _id: u64) {
      app::sleep(FIRST_CHECK_MS).await;
      check(false).await;
   }

   async fn pressed(key: String) {
      match key.as_str() {
         OPEN => open_report(),
         CHECK_NOW => check(true).await,
         _ => {},
      }
   }

   async fn changed(_key: String, _value: options::Value) {}

   fn draw(_tag: u32, _id: u64) -> Option<Drawing> {
      None
   }

   fn message_fits(_tag: u32, _message: &Message) -> bool {
      false
   }

   fn row_fits(_tag: u32, _target: On, _id: u64) -> bool {
      false
   }

   async fn touched(tag: u32, event: view::Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, view::Touch::Closed) => PAGE.set(None),
         (RECHECK, view::Touch::Pressed) => check(true).await,
         (COPY_REPORT, view::Touch::Pressed) => {
            match stored() {
               Some(report) => {
                  screen::copy(&report_text(&report));
                  screen::toast("Report copied");
               },
               None => screen::toast("There is no report yet"),
            }
         },
         _ => {},
      }
   }
}
