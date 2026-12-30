use velacord_sdk::{
   Hold,
   Message,
   Spot,
   ToJson,
   Tree,
   app,
   clock,
   clock::Moment,
   commands,
   commands::{
      Call,
      Slash,
   },
   menus,
   menus::{
      Choice,
      Menu,
      Row,
   },
   past,
   past::Cell,
   screen,
   screen::Shown,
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
   page: Option<Page>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn local_time(stamp: &str) -> String {
   clock::read(stamp).map_or_else(
      || stamp.to_owned(),
      |at| {
         let moment = Moment::here(at);
         format!("{} {}", moment.date().iso(), moment.time())
      },
   )
}

fn as_text(message: &Tree) -> String {
   let author = message.at("author");
   let name = author
      .as_ref()
      .and_then(|author| {
         let username = author.word("username")?;
         Some(
            match author.word("discriminator").filter(|tag| tag != "0") {
               Some(tag) => format!("{username}#{tag}"),
               None => username,
            },
         )
      })
      .unwrap_or_else(|| "unknown".to_owned());
   let when = message
      .word("timestamp")
      .map(|stamp| local_time(&stamp))
      .unwrap_or_default();
   let mut out = format!(
      "[{when}] {name}: {}",
      message.word("content").unwrap_or_default()
   );
   let attachments = message.list("attachments");
   if !attachments.is_empty() {
      out.push_str("\n  Attachments:");
      for attachment in &attachments {
         out.push_str(&format!(
            "\n    - {} ({})",
            attachment
               .word("filename")
               .unwrap_or_else(|| "file".to_owned()),
            attachment.word("url").unwrap_or_default()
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
            if let Some(value) = embed.word(key) {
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
   .or_else(|| node(0, &Part::Column(Stack::new(Gap::Small, Align::Stretch))))
}

fn show(text: String) -> Option<()> {
   let root = node(
      Hook::Page.into(),
      &Part::Column(Stack::new(Gap::Medium, Align::Stretch)),
   )?;
   let message = holder()?;
   message.put(
      &node(0, &Part::from(Words::new(text.clone(), Lettering::Code)))?,
      None,
   );
   root.put(&message, None);
   let footer = node(
      0,
      &Part::Row(Stack::new(Gap::Small, Align::Middle).wrapping()),
   )?;
   footer.put(
      &node(
         Hook::PageCopy.into(),
         &Part::from(Button::new("Copy All of It", ButtonLook::Second).named("Copy")),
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
            other
               .and_then(Cell::any_text)
               .and_then(|text| text.parse().ok())
               .unwrap_or(0)
         },
      };
      let name = row
         .any_text(1)
         .or_else(|| {
            row.any_text(2)
               .map(|id| id.trim_start_matches('0').to_owned())
         })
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
            .map(|name| name.to_json())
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
      let child = |label: &str| Choice::new(label);
      menus::add(
         Hook::Export,
         Menu::Message,
         &Row::new("Export message", "Copy").with(vec![
            child("Copy it as text"),
            child("Copy as JSON"),
            child("Show as text"),
         ]),
      )
      .needed("the menu of messages is missing")?;
      Slash::new(
         "exportcontacts",
         "Copies your friends, blocked people and friend requests as JSON",
      )
      .offer(Hook::Contacts);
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
