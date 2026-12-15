mod clock;
mod kit;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      VecDeque,
   },
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   entities::{
      Message,
      MessageFlags,
   },
   host::defer,
   json::Value,
   log::{
      Level,
      write,
   },
   navigation::{
      NavigationError,
      open_message,
   },
   stores::{
      Cell,
      find_message,
      sql,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Button,
      ButtonStyle,
      Choice,
      Component,
      Decorator,
      Dialog,
      DialogSize,
      MessageAction,
      Mounted,
      Node,
      Piece,
      Rendered,
      Space,
      TextStyle,
      add_message_action,
      copy,
      decorate,
      open_dialog,
      toast,
   },
};
use velacord_sdk::Decoration;

const ROW: u32 = 1;
const CLOSE: u32 = 2;
const OPEN: u32 = 3;
const COPY_LINK: u32 = 4;
const LONGEST_TEXT: usize = 300;
const FORWARD: u64 = 1;
const NOTE: u32 = 5;
const MUTED: u32 = 0xFF80_848E;
const MAX_REMEMBERED: usize = 2000;

struct Reference {
   guild:   Option<u64>,
   channel: Option<u64>,
   message: Option<u64>,
}

struct Snapshot {
   text:   String,
   extras: Vec<String>,
   author: Option<String>,
}

struct Origin {
   guild_name:   Option<String>,
   channel_name: Option<String>,
   channel_kind: Option<i64>,
   key_guild:    Option<u64>,
   known:        bool,
}

struct Target {
   guild:   Option<u64>,
   channel: u64,
   message: u64,
}

struct Shown {
   _mounted: Mounted,
   _nodes:   Vec<Node>,
   target:   Option<Target>,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static DECORATOR: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static NOTES: RefCell<Notes> = RefCell::new(Notes::default());
}

#[derive(Default)]
struct Notes {
   found: HashMap<u64, Option<String>>,
   order: VecDeque<u64>,
}

impl Notes {
   fn remember(&mut self, id: u64, note: Option<String>) {
      if self.found.insert(id, note).is_none() {
         self.order.push_back(id);
      }
      while self.order.len() > MAX_REMEMBERED {
         if let Some(old) = self.order.pop_front() {
            self.found.remove(&old);
         }
      }
   }
}

fn snowflake_of(value: &Value) -> Option<u64> {
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

fn field_id(value: &Value, key: &str) -> Option<u64> {
   value.get(key).as_ref().and_then(snowflake_of)
}

fn word(value: &Value, key: &str) -> Option<String> {
   value
      .get(key)
      .and_then(|value| value.text())
      .filter(|text| !text.trim().is_empty())
}

fn shortened(text: &str) -> String {
   if text.chars().count() <= LONGEST_TEXT {
      return text.to_owned();
   }
   let cut = text.chars().take(LONGEST_TEXT).collect::<String>();
   format!("{}…", cut.trim_end())
}

fn reference_of(json: &Value) -> Option<Reference> {
   let reference = json.get("message_reference")?;
   if reference.get("type").and_then(|kind| kind.unsigned()) != Some(FORWARD) {
      return None;
   }
   Some(Reference {
      guild:   field_id(&reference, "guild_id"),
      channel: field_id(&reference, "channel_id"),
      message: field_id(&reference, "message_id"),
   })
}

fn is_forward(message: &Message) -> bool {
   message.flags().contains(MessageFlags::HAS_SNAPSHOT)
      || !message.snapshots().is_empty()
      || reference_of(&message.json()).is_some()
}

fn extras_of(json: &Value) -> Vec<String> {
   let count = |key: &str| json.get(key).map(|list| list.items().len()).unwrap_or(0);
   let mut extras = Vec::new();
   match count("attachments") {
      0 => {},
      1 => extras.push("(attachment)".to_owned()),
      many => extras.push(format!("({many} attachments)")),
   }
   if count("sticker_items") > 0 {
      extras.push("(sticker)".to_owned());
   }
   if count("embeds") > 0 {
      extras.push("(embed)".to_owned());
   }
   extras
}

fn snapshot_of(message: &Message) -> Option<Snapshot> {
   if let Some(inner) = message.snapshots().into_iter().next() {
      let json = inner.json();
      let author = inner
         .author()
         .and_then(|author| author.username())
         .or_else(|| {
            let author = json.get("author")?;
            word(&author, "global_name").or_else(|| word(&author, "username"))
         });
      return Some(Snapshot {
         text: shortened(&inner.content().unwrap_or_default()),
         extras: extras_of(&json),
         author,
      });
   }
   let snapshots = message.json().get("message_snapshots")?;
   let first = snapshots.items().into_iter().next()?;
   let inner = first.get("message")?;
   let author = inner
      .get("author")
      .and_then(|author| word(&author, "global_name").or_else(|| word(&author, "username")));
   Some(Snapshot {
      text: shortened(&word(&inner, "content").unwrap_or_default()),
      extras: extras_of(&inner),
      author,
   })
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Real(_) | Cell::Null => None,
   }
   .filter(|text| !text.is_empty())
}

async fn first_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   match sql(query.to_owned(), args).await {
      Ok(found) => found.rows.into_iter().next().unwrap_or_default(),
      Err(err) => {
         write(Level::Debug, &format!("forward-origin: cache: {err}"));
         Vec::new()
      },
   }
}

async fn locate(reference: &Reference) -> Origin {
   let mut place = Origin {
      guild_name:   None,
      channel_name: None,
      channel_kind: None,
      key_guild:    None,
      known:        false,
   };
   if let Some(channel) = reference.channel {
      let row = first_row(
         "SELECT k, json_extract(CAST(v AS TEXT), '$.name'), json_extract(CAST(v AS TEXT), '$.type') \
          FROM channels WHERE k LIKE ? LIMIT 1",
         vec![format!("%:{channel:020}")],
      )
      .await;
      if let Some(key) = cell_text(row.first()) {
         place.known = true;
         place.key_guild = key
            .split_once(':')
            .and_then(|(guild, _)| guild.parse::<u64>().ok())
            .filter(|guild| *guild != 0);
         place.channel_name = cell_text(row.get(1));
         place.channel_kind = cell_text(row.get(2)).and_then(|kind| kind.parse().ok());
      }
   }
   if let Some(guild) = reference.guild.or(place.key_guild) {
      let row = first_row(
         "SELECT coalesce(json_extract(CAST(v AS TEXT), '$.properties.name'), \
          json_extract(CAST(v AS TEXT), '$.name')) FROM guilds WHERE k = ? LIMIT 1",
         vec![format!("{guild:020}")],
      )
      .await;
      place.guild_name = cell_text(row.first());
   }
   place
}

fn where_line(reference: &Reference, place: &Origin) -> String {
   if reference.guild.or(place.key_guild).is_some() {
      return place.guild_name.as_ref().map_or_else(
         || "A server you are not in".to_owned(),
         |name| format!("Server: {name}"),
      );
   }
   match place.channel_kind {
      Some(1) => "A direct message".to_owned(),
      Some(3) => "A group chat".to_owned(),
      _ if place.known => "A private chat".to_owned(),
      _ => "A chat or server you can't see".to_owned(),
   }
}

fn channel_line(reference: &Reference, place: &Origin) -> Option<String> {
   if reference.guild.or(place.key_guild).is_none() {
      return place.channel_name.as_ref().map(|name| format!("Chat: {name}"));
   }
   Some(place.channel_name.as_ref().map_or_else(
      || "Channel: not visible to you".to_owned(),
      |name| format!("Channel: #{name}"),
   ))
}

fn open_button(enabled: bool) -> Option<Node> {
   let label = if enabled {
      "Open original"
   } else {
      "Can't open: you are not in that channel"
   };
   Node::create(OPEN, &Component::Button(Button {
      label:    label.to_owned(),
      icon:     None,
      style:    ButtonStyle::Primary,
      active:   false,
      disabled: !enabled,
   }))
   .ok()
}

fn link_of(target: &Target) -> String {
   let guild = target.guild.map_or_else(|| "@me".to_owned(), |guild| guild.to_string());
   format!("https://discord.com/channels/{guild}/{}/{}", target.channel, target.message)
}

fn show(
   forward_id: u64,
   reference: &Reference,
   place: &Origin,
   snapshot: Option<&Snapshot>,
) -> Option<()> {
   let root = kit::column(0, Space::Md)?;
   let stats = kit::row(0, Space::Sm)?;
   let forwarded_at = clock::snowflake_ms(forward_id);
   if let Some(original) = reference.message {
      let written_at = clock::snowflake_ms(original);
      kit::add(&stats, kit::stat("Written", &clock::full(written_at), None, None));
      let gap = forwarded_at.saturating_sub(written_at);
      let later = format!("{} later", clock::span(gap));
      kit::add(
         &stats,
         kit::stat("Forwarded", &clock::full(forwarded_at), Some(later.as_str()), None),
      );
   } else {
      kit::add(&stats, kit::stat("Forwarded", &clock::full(forwarded_at), None, None));
   }
   kit::add(&root, Some(stats));
   let origin = kit::card(Some("Comes from"), None)?;
   kit::add(&origin, kit::text(&where_line(reference, place), TextStyle::Body));
   if let Some(line) = channel_line(reference, place) {
      kit::add(&origin, kit::text(&line, TextStyle::Body));
   }
   let author = snapshot
      .and_then(|snapshot| snapshot.author.clone())
      .map_or_else(
         || "Author: Discord does not share who wrote a forwarded message".to_owned(),
         |name| format!("Author: {name}"),
      );
   kit::add(&origin, kit::text(&author, TextStyle::Body));
   kit::add(&root, Some(origin));
   if let Some(snapshot) = snapshot {
      let preview = kit::card(Some("Forwarded text"), None)?;
      if snapshot.text.is_empty() {
         kit::add(&preview, kit::text("No text", TextStyle::Muted));
      } else {
         kit::add(&preview, kit::text(&snapshot.text, TextStyle::Body));
      }
      if !snapshot.extras.is_empty() {
         kit::add(&preview, kit::text(&snapshot.extras.join(" "), TextStyle::Muted));
      }
      kit::add(&root, Some(preview));
   }
   let target = match (reference.channel, reference.message) {
      (Some(channel), Some(message)) => Some(Target {
         guild: reference.guild.or(place.key_guild),
         channel,
         message,
      }),
      _ => None,
   };
   let footer = kit::row(0, Space::Sm)?;
   kit::add(&footer, kit::button(CLOSE, "Close", ButtonStyle::Secondary));
   if target.is_some() {
      kit::add(&footer, kit::button(COPY_LINK, "Copy link to original", ButtonStyle::Secondary));
   }
   kit::add(&footer, open_button(place.known && target.is_some()));
   let mounted = open_dialog(
      &Dialog {
         title:    "Forwarded from".to_owned(),
         subtitle: None,
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )
   .inspect_err(|err| write(Level::Warn, &format!("forward-origin: dialog: {}", err.name())))
   .ok()?;
   SHOWN.set(Some(Shown {
      _mounted: mounted,
      _nodes: vec![root, footer],
      target,
   }));
   Some(())
}

fn open_original() {
   let Some((guild, channel, message)) = SHOWN.with_borrow(|shown| {
      let target = shown.as_ref()?.target.as_ref()?;
      Some((target.guild, target.channel, target.message))
   }) else {
      toast("The original message is not known");
      return;
   };
   match open_message(guild, channel, message) {
      Ok(()) => {
         toast("Opening the original message");
         SHOWN.set(None);
      },
      Err(NavigationError::TooFast) => toast("One moment, still opening"),
      Err(NavigationError::NotOnThisPlatform) => toast("Opening messages is not available on this device"),
      Err(err) => {
         write(Level::Warn, &format!("forward-origin: open: {}", err.name()));
         toast("The original message could not be opened");
      },
   }
}

fn source_text(reference: &Reference, place: &Origin) -> String {
   if reference.guild.or(place.key_guild).is_some() {
      return match (&place.channel_name, &place.guild_name) {
         (Some(channel), Some(guild)) => format!("#{channel} in {guild}"),
         (None, Some(guild)) => format!("a channel in {guild} you can't see"),
         (Some(channel), None) => format!("#{channel}"),
         (None, None) => "a server you are not in".to_owned(),
      };
   }
   match place.channel_kind {
      Some(1) => place
         .channel_name
         .as_ref()
         .map_or_else(|| "a direct message".to_owned(), |name| format!("a direct message with {name}")),
      Some(3) => place
         .channel_name
         .as_ref()
         .map_or_else(|| "a group chat".to_owned(), |name| format!("the group chat {name}")),
      _ if place.known => "a private chat".to_owned(),
      _ => "a chat or server you can't see".to_owned(),
   }
}

async fn note_for(message: &Message) -> Option<String> {
   if !is_forward(message) {
      return None;
   }
   let reference = reference_of(&message.json())?;
   let place = locate(&reference).await;
   let mut text = format!("Forwarded from {}", source_text(&reference, &place));
   if let (Some(original), Some(forward)) = (reference.message, message.id()) {
      let gap = clock::snowflake_ms(forward).saturating_sub(clock::snowflake_ms(original));
      if gap >= 3_600_000 {
         text.push_str(&format!(" \u{b7} written {} earlier", clock::span(gap)));
      }
   }
   Some(text)
}

async fn look_up(id: u64) {
   let note = match find_message(id).await {
      Some(message) => note_for(&message).await,
      None => None,
   };
   let shown = note.is_some();
   NOTES.with_borrow_mut(|notes| notes.remember(id, note));
   if shown {
      DECORATOR.with_borrow(|decorator| {
         if let Some(decorator) = decorator {
            decorator.invalidate(Some(id));
         }
      });
   }
}

struct ForwardOrigin;

#[velacord_sdk::plugin(
   grants: [gateway, navigation],
   description: "Shows under forwarded messages where they came from and how old they are, with the full details and the original a right click away",
   version: "1.1.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ForwardOrigin {
   async fn init() -> Result<(), String> {
      let action = add_message_action(ROW, &MessageAction {
         row:         Choice {
            label:  "Where was this forwarded from".to_owned(),
            icon:   Some(Icon::Mana("CircleInformation".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      if let Ok(decorator) = decorate(NOTE, Decoration::MessageContent.name(), 0) {
         DECORATOR.set(Some(decorator));
      }
      Ok(())
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      let text = NOTES.with_borrow_mut(|notes| {
         match notes.found.get(&id) {
            Some(note) => note.clone(),
            None => {
               notes.remember(id, None);
               defer(NOTE, id);
               None
            },
         }
      })?;
      Some(Rendered {
         pieces: vec![Piece {
            text:  format!("\u{21aa} {text}"),
            color: Some(MUTED),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(_tag: u32, id: u64) {
      look_up(id).await;
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      is_forward(message)
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      if !is_forward(message) {
         toast("This message was not forwarded");
         return;
      }
      let reference = reference_of(&message.json()).unwrap_or(Reference {
         guild:   None,
         channel: None,
         message: None,
      });
      let origin = locate(&reference).await;
      let snapshot = snapshot_of(message);
      let forward_id = message.id().unwrap_or(0);
      SHOWN.set(None);
      if show(forward_id, &reference, &origin, snapshot.as_ref()).is_none() {
         toast("The forward details could not be opened");
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (CLOSE, Event::Press) | (_, Event::Dismissed) => SHOWN.set(None),
         (OPEN, Event::Press) => open_original(),
         (COPY_LINK, Event::Press) => {
            match SHOWN.with_borrow(|shown| shown.as_ref()?.target.as_ref().map(link_of)) {
               Some(link) => {
                  copy(&link);
                  toast("Link copied");
               },
               None => toast("The original message is not known"),
            }
         },
         _ => {},
      }
   }
}
