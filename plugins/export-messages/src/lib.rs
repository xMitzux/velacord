use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   entities::Message,
   host::local_offset,
   json::Value,
   log::{
      Level,
      write,
   },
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
      Card,
      Choice,
      Component,
      MessageAction,
      Mounted,
      Node,
      Space,
      Stack,
      Text,
      TextStyle,
      add_message_action,
      copy,
      open_page,
      toast,
   },
};

const COPY_TEXT: u32 = 0;
const COPY_JSON: u32 = 1;
const SHOW_TEXT: u32 = 2;
const VIOLET: u32 = 0x7C_5CF6;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Export,
   Contacts,
   Page,
   PageCopy,
}

struct Page {
   _mounted: Mounted,
   text:     String,
}

#[derive(Default)]
struct State {
   action:   Option<Action>,
   contacts: Option<Command>,
   page:     Option<Page>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn days_to_date(days: i64) -> (i64, u32, u32) {
   let shifted = days + 719_468;
   let era = shifted.div_euclid(146_097);
   let day_of_era = shifted.rem_euclid(146_097);
   let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
   let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
   let month_index = (5 * day_of_year + 2) / 153;
   let day = u32::try_from(day_of_year - (153 * month_index + 2) / 5 + 1).unwrap_or(1);
   let month = u32::try_from(if month_index < 10 { month_index + 3 } else { month_index - 9 }).unwrap_or(1);
   let year = year_of_era + era * 400 + i64::from(month <= 2);
   (year, month, day)
}

fn date_to_days(year: i64, month: u32, day: u32) -> i64 {
   let year = year - i64::from(month <= 2);
   let era = year.div_euclid(400);
   let year_of_era = year.rem_euclid(400);
   let month = i64::from(month);
   let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
   let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
   era * 146_097 + day_of_era - 719_468
}

fn parse_iso(stamp: &str) -> Option<i64> {
   let number = |range: std::ops::Range<usize>| stamp.get(range)?.parse::<i64>().ok();
   let year = number(0..4)?;
   let month = u32::try_from(number(5..7)?).ok()?;
   let day = u32::try_from(number(8..10)?).ok()?;
   let hour = number(11..13)?;
   let minute = number(14..16)?;
   let second = number(17..19)?;
   let mut seconds = date_to_days(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
   let zone = stamp.get(19..).unwrap_or_default();
   let zone = zone.trim_start_matches(|letter: char| letter == '.' || letter.is_ascii_digit());
   if let Some(sign) = zone.chars().next().filter(|sign| *sign == '+' || *sign == '-') {
      let hours = zone.get(1..3).and_then(|text| text.parse::<i64>().ok()).unwrap_or(0);
      let minutes = zone.get(4..6).and_then(|text| text.parse::<i64>().ok()).unwrap_or(0);
      let offset = hours * 3600 + minutes * 60;
      seconds -= if sign == '+' { offset } else { -offset };
   }
   Some(seconds)
}

fn local_time(stamp: &str) -> String {
   let Some(seconds) = parse_iso(stamp) else {
      return stamp.to_owned();
   };
   let offset = u64::try_from(seconds)
      .ok()
      .and_then(|at| local_offset(at.saturating_mul(1000)))
      .map_or(0, i64::from);
   let local = seconds + offset;
   let (year, month, day) = days_to_date(local.div_euclid(86_400));
   let in_day = local.rem_euclid(86_400);
   format!(
      "{year:04}-{month:02}-{day:02} {:02}:{:02}",
      in_day / 3600,
      (in_day / 60) % 60
   )
}

fn field(value: &Value, key: &str) -> Option<String> {
   value.get(key).and_then(|found| found.text()).filter(|text| !text.is_empty())
}

fn as_text(message: &Value) -> String {
   let author = message.get("author");
   let name = author
      .as_ref()
      .and_then(|author| {
         let username = field(author, "username")?;
         Some(match field(author, "discriminator").filter(|tag| tag != "0") {
            Some(tag) => format!("{username}#{tag}"),
            None => username,
         })
      })
      .unwrap_or_else(|| "unknown".to_owned());
   let when = field(message, "timestamp").map(|stamp| local_time(&stamp)).unwrap_or_default();
   let mut out = format!("[{when}] {name}: {}", field(message, "content").unwrap_or_default());
   let attachments = message.get("attachments").map(|list| list.items()).unwrap_or_default();
   if !attachments.is_empty() {
      out.push_str("\n  Attachments:");
      for attachment in &attachments {
         out.push_str(&format!(
            "\n    - {} ({})",
            field(attachment, "filename").unwrap_or_else(|| "file".to_owned()),
            field(attachment, "url").unwrap_or_default()
         ));
      }
   }
   let embeds = message.get("embeds").map(|list| list.items()).unwrap_or_default();
   if !embeds.is_empty() {
      out.push_str("\n  Embeds:");
      for embed in &embeds {
         for (key, label) in [("title", "Title"), ("description", "Description"), ("url", "URL")] {
            if let Some(value) = field(embed, key) {
               out.push_str(&format!("\n    {label}: {value}"));
            }
         }
      }
   }
   out
}

fn node(tag: u32, component: &Component) -> Option<Node> {
   Node::create(tag, component)
      .inspect_err(|err| write(Level::Warn, &format!("building the export page: {}", err.name())))
      .ok()
}

fn holder() -> Option<Node> {
   Node::create_card(0, &Card {
      title:  Some("Message".to_owned()),
      accent: Some(VIOLET),
   })
   .ok()
   .or_else(|| {
      node(
         0,
         &Component::Column(Stack {
            gap:   Space::Sm,
            align: Align::Stretch,
            wrap:  false,
         }),
      )
   })
}

fn show(text: String) -> Option<()> {
   let root = node(
      Hook::Page.into(),
      &Component::Column(Stack {
         gap:   Space::Md,
         align: Align::Stretch,
         wrap:  false,
      }),
   )?;
   let message = holder()?;
   message.insert(
      &node(
         0,
         &Component::Text(Text {
            value: text.clone(),
            style: TextStyle::Code,
            color: None,
         }),
      )?,
      None,
   );
   root.insert(&message, None);
   let footer = node(
      0,
      &Component::Row(Stack {
         gap:   Space::Sm,
         align: Align::Center,
         wrap:  true,
      }),
   )?;
   footer.insert(
      &node(
         Hook::PageCopy.into(),
         &Component::Button(Button {
            label:    "Copy this text".to_owned(),
            icon:     Some(Icon::Mana("Copy".to_owned())),
            style:    ButtonStyle::Secondary,
            active:   false,
            disabled: false,
         }),
      )?,
      None,
   );
   root.insert(&footer, None);
   let mounted = open_page("Exported message", &root).ok()?;
   STATE.with_borrow_mut(|state| {
      state.page = Some(Page {
         _mounted: mounted,
         text,
      });
   });
   Some(())
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

fn quoted(text: &str) -> String {
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for letter in text.chars() {
      match letter {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         letter if u32::from(letter) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(letter))),
         letter => out.push(letter),
      }
   }
   out.push('"');
   out
}

async fn contacts() -> Result<(usize, String), String> {
   let rows = sql(
      "SELECT json_extract(CAST(r.v AS TEXT), '$.type') AS kind, \
       json_extract(CAST(u.v AS TEXT), '$.username') AS name, r.k AS id \
       FROM relationships r LEFT JOIN users u ON u.k = r.k"
         .to_owned(),
      Vec::new(),
   )
   .await?;
   let mut groups: [Vec<String>; 4] = Default::default();
   for row in &rows.rows {
      let kind = match row.first() {
         Some(Cell::Integer(kind)) => *kind,
         other => text_of(other).and_then(|text| text.parse().ok()).unwrap_or(0),
      };
      let name = text_of(row.get(1))
         .or_else(|| text_of(row.get(2)).map(|id| id.trim_start_matches('0').to_owned()))
         .unwrap_or_default();
      if let Some(group) = usize::try_from(kind - 1).ok().and_then(|index| groups.get_mut(index)) {
         group.push(name);
      }
   }
   let list = |names: &[String]| {
      format!("[{}]", names.iter().map(|name| quoted(name)).collect::<Vec<_>>().join(","))
   };
   let json = format!(
      r#"{{"friendsAdded":{},"blockedUsers":{},"incomingFriendRequests":{},"outgoingFriendRequests":{}}}"#,
      list(&groups[0]),
      list(&groups[1]),
      list(&groups[2]),
      list(&groups[3])
   );
   Ok((groups[0].len(), json))
}

struct ExportMessages;

#[velacord_sdk::plugin(
   grants: [gateway],
   tags: Hook,
   description: "Copies any message as plain text or JSON, and your friends list with /exportcontacts",
   version: "1.1.0",
   author: "Velacord",
)]
impl Plugin for ExportMessages {
   async fn init() -> Result<(), String> {
      let child = |label: &str| Choice {
         label:  label.to_owned(),
         icon:   None,
         danger: false,
      };
      let action = add_message_action(Hook::Export.into(), &MessageAction {
         row:         Choice {
            label:  "Export message".to_owned(),
            icon:   Some(Icon::Mana("Copy".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    vec![child("Copy as text"), child("Copy as JSON"), child("Show as text")],
      })
      .map_err(|err| format!("no message menu: {}", err.name()))?;
      let contacts = register(
         Hook::Contacts.into(),
         "exportcontacts",
         "Copies your friends, blocked people and friend requests as JSON",
         None,
      )
      .inspect_err(|err| write(Level::Info, &format!("no /exportcontacts: {err:?}")))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.action = Some(action);
         state.contacts = contacts;
      });
      Ok(())
   }

   async fn message_action(_tag: Hook, child: Option<u32>, message: &Message) {
      let json = message.json();
      match child.unwrap_or(COPY_TEXT) {
         COPY_JSON => {
            copy(&json.to_pretty_text());
            toast("Copied the message as JSON");
         },
         SHOW_TEXT => {
            if show(as_text(&json)).is_none() {
               toast("Couldn't open the export");
            }
         },
         _ => {
            copy(&as_text(&json));
            toast("Copied the message as text");
         },
      }
   }

   async fn command(_tag: Hook, _args: String, _place: Place) -> Outcome {
      match contacts().await {
         Ok((friends, json)) => {
            copy(&json);
            toast("Contacts copied");
            Outcome::Reply(format!("Copied your contacts ({friends} friends) to the clipboard."))
         },
         Err(err) => {
            write(Level::Warn, &format!("reading contacts: {err}"));
            toast("Couldn't read your contacts");
            Outcome::Reply("Couldn't read your contacts. Try again in a moment.".to_owned())
         },
      }
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      match (tag, event) {
         (Hook::Page, Event::Dismissed) => STATE.with_borrow_mut(|state| state.page = None),
         (Hook::PageCopy, Event::Press) => {
            if let Some(text) = STATE.with_borrow(|state| state.page.as_ref().map(|page| page.text.clone())) {
               copy(&text);
               toast("Copied");
            }
         },
         _ => {},
      }
   }
}
