use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Tree,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   past::{
      self,
      Cell,
   },
   screen::{
      self,
      Shown,
   },
   view::{
      Align,
      Button,
      ButtonLook,
      Card,
      Gap,
      Lettering,
      Node,
      Part,
      Stack,
      Touch,
      Words,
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
   _mounted: Shown,
   text:     String,
}

#[derive(Default)]
struct State {
   action:   Option<Entry>,
   contacts: Option<Command>,
   page:     Option<Page>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn days_to_date(days: i64) -> (i64, u32, u32) {
   let guess = 1970 + (days * 400).div_euclid(146_097);
   let year = guess + i64::from(new_year(guess + 1) <= days) - i64::from(new_year(guess) > days);
   let mut left = days - new_year(year);
   let mut month = 1;
   for length in month_lengths(year) {
      if left < length {
         break;
      }
      left -= length;
      month += 1;
   }
   (year, month, u32::try_from(left + 1).unwrap_or(1))
}

fn date_to_days(year: i64, month: u32, day: u32) -> i64 {
   let earlier_months = month_lengths(year)
      .into_iter()
      .zip(1..month)
      .map(|(length, _)| length)
      .sum::<i64>();
   new_year(year) + earlier_months + i64::from(day) - 1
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
   if let Some(sign) = zone
      .chars()
      .next()
      .filter(|sign| *sign == '+' || *sign == '-')
   {
      let hours = zone
         .get(1..3)
         .and_then(|text| text.parse::<i64>().ok())
         .unwrap_or(0);
      let minutes = zone
         .get(4..6)
         .and_then(|text| text.parse::<i64>().ok())
         .unwrap_or(0);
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
      .and_then(|at| app::utc_offset(at.saturating_mul(1000)))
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

fn field(value: &Tree, key: &str) -> Option<String> {
   value
      .field(key)
      .and_then(|found| found.as_text())
      .filter(|text| !text.is_empty())
}

fn as_text(message: &Tree) -> String {
   let author = message.at("author");
   let name = author
      .as_ref()
      .and_then(|author| {
         let username = field(author, "username")?;
         Some(
            match field(author, "discriminator").filter(|tag| tag != "0") {
               Some(tag) => format!("{username}#{tag}"),
               None => username,
            },
         )
      })
      .unwrap_or_else(|| "unknown".to_owned());
   let when = field(message, "timestamp")
      .map(|stamp| local_time(&stamp))
      .unwrap_or_default();
   let mut out = format!(
      "[{when}] {name}: {}",
      field(message, "content").unwrap_or_default()
   );
   let attachments = message.list("attachments");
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
   let embeds = message.list("embeds");
   if !embeds.is_empty() {
      out.push_str("\n  Embeds:");
      for embed in &embeds {
         for (key, label) in [
            ("title", "Title"),
            ("description", "Description"),
            ("url", "URL"),
         ] {
            if let Some(value) = field(embed, key) {
               out.push_str(&format!("\n    {label}: {value}"));
            }
         }
      }
   }
   out
}

fn node(tag: u32, component: &Part) -> Option<Node> {
   Node::new(tag, component)
      .inspect_err(|err| app::warn(&format!("building the export page: {}", err.name())))
      .ok()
}

fn holder() -> Option<Node> {
   Node::new(
      0,
      &Part::Card(Card {
         title: Some("Message".to_owned()),
         edge:  Some(VIOLET),
      }),
   )
   .ok()
   .or_else(|| {
      node(
         0,
         &Part::Column(Stack {
            gap:   Gap::Small,
            align: Align::Stretch,
            wraps: false,
         }),
      )
   })
}

fn show(text: String) -> Option<()> {
   let root = node(
      Hook::Page.into(),
      &Part::Column(Stack {
         gap:   Gap::Medium,
         align: Align::Stretch,
         wraps: false,
      }),
   )?;
   let message = holder()?;
   message.put(
      &node(
         0,
         &Part::Words(Words {
            text:      text.clone(),
            lettering: Lettering::Code,
            color:     None,
         }),
      )?,
      None,
   );
   root.put(&message, None);
   let footer = node(
      0,
      &Part::Row(Stack {
         gap:   Gap::Small,
         align: Align::Middle,
         wraps: true,
      }),
   )?;
   footer.put(
      &node(
         Hook::PageCopy.into(),
         &Part::Button(Button {
            label:    "Copy this text".to_owned(),
            icon:     Some(Icon::Named("Copy".to_owned())),
            look:     ButtonLook::Second,
            active:   false,
            disabled: false,
         }),
      )?,
      None,
   );
   root.put(&footer, None);
   let mounted = screen::open_page("Exported message", &root).ok()?;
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
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

fn quoted(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         b'\n' => "\\n".to_owned(),
         byte => format!("\\u{byte:04x}"),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

async fn contacts() -> Result<(usize, String), String> {
   let rows = past::ask(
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
         Some(Cell::Whole(kind)) => *kind,
         other => {
            text_of(other)
               .and_then(|text| text.parse().ok())
               .unwrap_or(0)
         },
      };
      let name = text_of(row.get(1))
         .or_else(|| text_of(row.get(2)).map(|id| id.trim_start_matches('0').to_owned()))
         .unwrap_or_default();
      if let Some(group) = usize::try_from(kind - 1)
         .ok()
         .and_then(|index| groups.get_mut(index))
      {
         group.push(name);
      }
   }
   let list = |names: &[String]| {
      format!(
         "[{}]",
         names
            .iter()
            .map(|name| quoted(name))
            .collect::<Vec<_>>()
            .join(",")
      )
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
   tags: Hook,
   description: "Copies any message as plain text or JSON, and your friends list with /exportcontacts",
   version: "1.1.1",
   author: "Velacord",
)]
impl Plugin for ExportMessages {
   async fn start() -> Result<(), String> {
      let child = |label: &str| {
         Choice {
            label:  label.to_owned(),
            icon:   None,
            danger: false,
         }
      };
      let action = menus::add(Hook::Export, Menu::Message, &Row {
         face:       Choice {
            label:  "Export message".to_owned(),
            icon:   Some(Icon::Named("Copy".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   vec![
            child("Copy as text"),
            child("Copy as JSON"),
            child("Show as text"),
         ],
      })
      .map_err(|err| format!("no message menu: {}", err.name()))?;
      let contacts = commands::add(
         Hook::Contacts,
         "exportcontacts",
         "Copies your friends, blocked people and friend requests as JSON",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("no /exportcontacts: {err:?}")))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.action = Some(action);
         state.contacts = contacts;
      });
      Ok(())
   }

   async fn message_chosen(_tag: Hook, child: Option<u32>, message: &Message) {
      let json = message;
      match child.unwrap_or(COPY_TEXT) {
         COPY_JSON => {
            screen::copy(&json.json(true));
            screen::toast("Copied the message as JSON");
         },
         SHOW_TEXT => {
            if show(as_text(&json)).is_none() {
               screen::toast("Couldn't open the export");
            }
         },
         _ => {
            screen::copy(&as_text(&json));
            screen::toast("Copied the message as text");
         },
      }
   }

   async fn run(_tag: Hook, _call: Call) -> commands::Answer {
      match contacts().await {
         Ok((friends, json)) => {
            screen::copy(&json);
            screen::toast("Contacts copied");
            commands::Answer::Reply(format!(
               "Copied your contacts ({friends} friends) to the clipboard."
            ))
         },
         Err(err) => {
            app::warn(&format!("reading contacts: {err}"));
            screen::toast("Couldn't read your contacts");
            commands::Answer::Reply(
               "Couldn't read your contacts. Try again in a moment.".to_owned(),
            )
         },
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Page, Touch::Closed) => STATE.with_borrow_mut(|state| state.page = None),
         (Hook::PageCopy, Touch::Pressed) => {
            if let Some(text) =
               STATE.with_borrow(|state| state.page.as_ref().map(|page| page.text.clone()))
            {
               screen::copy(&text);
               screen::toast("Copied");
            }
         },
         _ => {},
      }
   }
}
