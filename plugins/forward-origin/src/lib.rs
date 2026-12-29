mod clock;
use std::{
   cell::RefCell,
   collections::{
      HashMap,
      VecDeque,
   },
};

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Tree,
   Trouble,
   app::{
      self,
      Level,
   },
   build,
   data::mark,
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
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
      Dialog,
      DialogSize,
   },
   travel,
   view::{
      Button,
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Part,
      Touch,
   },
};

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
   _mounted: screen::Shown,
   _nodes:   Vec<Node>,
   target:   Option<Target>,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static DECORATOR: RefCell<Option<Marker>> = const { RefCell::new(None) };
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

fn snowflake_of(value: &Tree) -> Option<u64> {
   value.as_id().or_else(|| value.as_text()?.parse().ok())
}

fn field_id(value: &Tree, key: &str) -> Option<u64> {
   value.field(key).as_ref().and_then(snowflake_of)
}

fn word(value: &Tree, key: &str) -> Option<String> {
   value
      .field(key)
      .and_then(|value| value.as_text())
      .filter(|text| !text.trim().is_empty())
}

fn shortened(text: &str) -> String {
   if text.chars().count() <= LONGEST_TEXT {
      return text.to_owned();
   }
   let cut = text.chars().take(LONGEST_TEXT).collect::<String>();
   format!("{}…", cut.trim_end())
}

fn reference_of(json: &Tree) -> Option<Reference> {
   let reference = json.at("message_reference")?;
   if reference.id("type") != Some(FORWARD) {
      return None;
   }
   Some(Reference {
      guild:   field_id(&reference, "guild_id"),
      channel: field_id(&reference, "channel_id"),
      message: field_id(&reference, "message_id"),
   })
}

fn is_forward(message: &Message) -> bool {
   message.marked(mark::FORWARD)
      || !message.list("message_snapshots/*/message").is_empty()
      || reference_of(message).is_some()
}

fn extras_of(json: &Tree) -> Vec<String> {
   let count = |key: &str| json.field(key).map(|list| list.items().len()).unwrap_or(0);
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
   if let Some(inner) = message
      .list("message_snapshots/*/message")
      .into_iter()
      .next()
   {
      let author = inner.text("author/username").or_else(|| {
         let author = inner.at("author")?;
         word(&author, "global_name").or_else(|| word(&author, "username"))
      });
      return Some(Snapshot {
         text: shortened(&inner.content().unwrap_or_default()),
         extras: extras_of(&inner),
         author,
      });
   }
   let snapshots = message.at("message_snapshots")?;
   let first = snapshots.items().into_iter().next()?;
   let inner = first.at("message")?;
   let author = inner
      .at("author")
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
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      Cell::Number(_) | Cell::Nothing => None,
   }
   .filter(|text| !text.is_empty())
}

async fn first_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   match past::ask(query.to_owned(), args).await {
      Ok(found) => found.rows.into_iter().next().unwrap_or_default(),
      Err(err) => {
         app::log(Level::Debug, &format!("forward-origin: cache: {err}"));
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
      return place
         .channel_name
         .as_ref()
         .map(|name| format!("Chat: {name}"));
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
   Node::new(
      OPEN,
      &Part::Button(Button {
         label:    label.to_owned(),
         icon:     None,
         look:     ButtonLook::Main,
         active:   false,
         disabled: !enabled,
      }),
   )
   .ok()
}

fn link_of(target: &Target) -> String {
   let guild = target
      .guild
      .map_or_else(|| "@me".to_owned(), |guild| guild.to_string());
   format!(
      "https://discord.com/channels/{guild}/{}/{}",
      target.channel, target.message
   )
}

fn show(
   forward_id: u64,
   reference: &Reference,
   place: &Origin,
   snapshot: Option<&Snapshot>,
) -> Option<()> {
   let root = build::column(0, Gap::Medium)?;
   let stats = build::row(0, Gap::Small)?;
   let forwarded_at = clock::snowflake_ms(forward_id);
   if let Some(original) = reference.message {
      let written_at = clock::snowflake_ms(original);
      build::add(
         &stats,
         build::stat("Written", &clock::full(written_at), None, None),
      );
      let gap = forwarded_at.saturating_sub(written_at);
      let later = format!("{} later", clock::span(gap));
      build::add(
         &stats,
         build::stat(
            "Forwarded",
            &clock::full(forwarded_at),
            Some(later.as_str()),
            None,
         ),
      );
   } else {
      build::add(
         &stats,
         build::stat("Forwarded", &clock::full(forwarded_at), None, None),
      );
   }
   build::add(&root, Some(stats));
   let origin = build::card(Some("Comes from"), None)?;
   build::add(
      &origin,
      build::text(&where_line(reference, place), Lettering::Normal),
   );
   if let Some(line) = channel_line(reference, place) {
      build::add(&origin, build::text(&line, Lettering::Normal));
   }
   let author = snapshot
      .and_then(|snapshot| snapshot.author.clone())
      .map_or_else(
         || "Author: Discord does not share who wrote a forwarded message".to_owned(),
         |name| format!("Author: {name}"),
      );
   build::add(&origin, build::text(&author, Lettering::Normal));
   build::add(&root, Some(origin));
   if let Some(snapshot) = snapshot {
      let preview = build::card(Some("Forwarded text"), None)?;
      if snapshot.text.is_empty() {
         build::add(&preview, build::text("No text", Lettering::Quiet));
      } else {
         build::add(&preview, build::text(&snapshot.text, Lettering::Normal));
      }
      if !snapshot.extras.is_empty() {
         build::add(
            &preview,
            build::text(&snapshot.extras.join(" "), Lettering::Quiet),
         );
      }
      build::add(&root, Some(preview));
   }
   let target = match (reference.channel, reference.message) {
      (Some(channel), Some(message)) => {
         Some(Target {
            guild: reference.guild.or(place.key_guild),
            channel,
            message,
         })
      },
      _ => None,
   };
   let footer = build::row(0, Gap::Small)?;
   build::add(&footer, build::button(CLOSE, "Close", ButtonLook::Second));
   if target.is_some() {
      build::add(
         &footer,
         build::button(COPY_LINK, "Copy link to original", ButtonLook::Second),
      );
   }
   build::add(&footer, open_button(place.known && target.is_some()));
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Forwarded from".to_owned(),
         subtitle: None,
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )
   .inspect_err(|err| app::warn(&format!("forward-origin: dialog: {}", err.name())))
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
      screen::toast("The original message is not known");
      return;
   };
   match travel::to_message(guild, channel, message) {
      Ok(()) => {
         screen::toast("Opening the original message");
         SHOWN.set(None);
      },
      Err(Trouble::TooSoon) => screen::toast("One moment, still opening"),
      Err(Trouble::OtherSystem) => {
         screen::toast("Opening messages is not available on this device")
      },
      Err(err) => {
         app::warn(&format!("forward-origin: open: {}", err.name()));
         screen::toast("The original message could not be opened");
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
      Some(1) => {
         place.channel_name.as_ref().map_or_else(
            || "a direct message".to_owned(),
            |name| format!("a direct message with {name}"),
         )
      },
      Some(3) => {
         place.channel_name.as_ref().map_or_else(
            || "a group chat".to_owned(),
            |name| format!("the group chat {name}"),
         )
      },
      _ if place.known => "a private chat".to_owned(),
      _ => "a chat or server you can't see".to_owned(),
   }
}

async fn note_for(message: &Message) -> Option<String> {
   if !is_forward(message) {
      return None;
   }
   let reference = reference_of(message)?;
   let place = locate(&reference).await;
   let mut text = format!("Forwarded from {}", source_text(&reference, &place));
   if let (Some(original), Some(forward)) = (reference.message, message.id("id")) {
      let gap = clock::snowflake_ms(forward).saturating_sub(clock::snowflake_ms(original));
      if gap >= 3_600_000 {
         text.push_str(&format!(" \u{b7} written {} earlier", clock::span(gap)));
      }
   }
   Some(text)
}

async fn look_up(id: u64) {
   let note = match past::message(id).await {
      Some(message) => note_for(&message).await,
      None => None,
   };
   let shown = note.is_some();
   NOTES.with_borrow_mut(|notes| notes.remember(id, note));
   if shown {
      DECORATOR.with_borrow(|decorator| {
         if let Some(decorator) = decorator {
            decorator.refresh(Some(id));
         }
      });
   }
}

struct ForwardOrigin;

#[velacord_sdk::plugin(
   description: "Shows under forwarded messages where they came from and how old they are, with the full details and the original a right click away",
   version: "1.1.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ForwardOrigin {
   async fn start() -> Result<(), String> {
      let action = menus::add(ROW, Menu::Message, &Row {
         face:       Choice {
            label:  "Where was this forwarded from".to_owned(),
            icon:   Some(Icon::Named("CircleInformation".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      if let Ok(decorator) = marks::add(NOTE, Place::MessageContent, 0) {
         DECORATOR.set(Some(decorator));
      }
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let text = NOTES.with_borrow_mut(|notes| {
         match notes.found.get(&id) {
            Some(note) => note.clone(),
            None => {
               notes.remember(id, None);
               app::later(NOTE, id);
               None
            },
         }
      })?;
      Some(Drawing {
         pieces: vec![Piece {
            text:    format!("\u{21aa} {text}"),
            color:   Some(MUTED),
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }

   async fn later(_tag: u32, id: u64) {
      look_up(id).await;
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      is_forward(message)
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      if !is_forward(message) {
         screen::toast("This message was not forwarded");
         return;
      }
      let reference = reference_of(message).unwrap_or(Reference {
         guild:   None,
         channel: None,
         message: None,
      });
      let origin = locate(&reference).await;
      let snapshot = snapshot_of(message);
      let forward_id = message.id("id").unwrap_or(0);
      SHOWN.set(None);
      if show(forward_id, &reference, &origin, snapshot.as_ref()).is_none() {
         screen::toast("The forward details could not be opened");
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (CLOSE, Touch::Pressed) | (_, Touch::Closed) => SHOWN.set(None),
         (OPEN, Touch::Pressed) => open_original(),
         (COPY_LINK, Touch::Pressed) => {
            match SHOWN.with_borrow(|shown| shown.as_ref()?.target.as_ref().map(link_of)) {
               Some(link) => {
                  screen::copy(&link);
                  screen::toast("Link copied");
               },
               None => screen::toast("The original message is not known"),
            }
         },
         _ => {},
      }
   }
}
