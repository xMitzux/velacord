mod clock;
mod kit;

use std::{
   cell::RefCell,
   collections::HashSet,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   discord::{
      RequestError,
      get,
   },
   entities::Message,
   host::now,
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   navigation::{
      NavigationError,
      open_message,
   },
   stores::find_message,
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      ButtonStyle,
      Choice,
      Dialog,
      DialogSize,
      MessageAction,
      Mounted,
      Node,
      Space,
      TextStyle,
      add_message_action,
      open_dialog,
      toast,
   },
};

const ROW: u32 = 1;
const CLOSE: u32 = 2;
const JUMP: u32 = 100;
const MOST_STEPS: usize = 25;
const LONGEST_TEXT: usize = 300;

struct Entry {
   id:       u64,
   channel:  u64,
   author:   String,
   text:     String,
   extras:   Vec<String>,
   is_start: bool,
}

struct Next {
   id:        u64,
   channel:   u64,
   preloaded: Option<Value>,
}

enum Ending {
   Complete,
   Missing,
   TooLong,
}

struct Shown {
   _mounted: Mounted,
   _nodes:   Vec<Node>,
   guild:    Option<u64>,
   targets:  Vec<(u64, u64)>,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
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
   let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= LONGEST_TEXT {
      return flat;
   }
   let cut = flat.chars().take(LONGEST_TEXT).collect::<String>();
   format!("{}…", cut.trim_end())
}

fn count(value: &Value, key: &str) -> usize {
   value.get(key).map(|list| list.items().len()).unwrap_or(0)
}

fn entry_from(json: &Value, id: u64, channel: u64) -> Entry {
   let author = json.get("author");
   let name = author
      .as_ref()
      .and_then(|author| word(author, "global_name").or_else(|| word(author, "username")))
      .unwrap_or_else(|| "Unknown user".to_owned());
   let mut extras = Vec::new();
   let files = count(json, "attachments");
   if files == 1 {
      extras.push("(attachment)".to_owned());
   } else if files > 1 {
      extras.push(format!("({files} attachments)"));
   }
   if count(json, "sticker_items") > 0 {
      extras.push("(sticker)".to_owned());
   }
   let content = word(json, "content").unwrap_or_default();
   if content.is_empty() && extras.is_empty() && count(json, "embeds") > 0 {
      extras.push("(embed)".to_owned());
   }
   Entry {
      id: field_id(json, "id").unwrap_or(id),
      channel: field_id(json, "channel_id").unwrap_or(channel),
      author: name,
      text: shortened(&content),
      extras,
      is_start: false,
   }
}

fn parent_in_json(json: &Value, channel: u64) -> Option<Next> {
   let reference = json.get("message_reference")?;
   let kind = reference.get("type").and_then(|kind| kind.unsigned()).unwrap_or(0);
   if kind == 1 {
      return None;
   }
   let id = field_id(&reference, "message_id")?;
   let preloaded = json
      .get("referenced_message")
      .filter(|parent| parent.kind() == Kind::Object);
   Some(Next {
      id,
      channel: field_id(&reference, "channel_id").unwrap_or(channel),
      preloaded,
   })
}

async fn from_cache_or_api(id: u64, channel: u64, warned: &mut bool) -> Result<Option<Value>, ()> {
   if let Some(message) = find_message(id).await {
      return Ok(Some(message.json()));
   }
   if !*warned {
      toast("Loading the reply chain");
      *warned = true;
   }
   let path = format!("/channels/{channel}/messages?around={id}&limit=1");
   match get(path).await {
      Ok(response) if response.status == 200 => {
         let Some(list) = Value::parse(&response.body) else {
            return Ok(None);
         };
         Ok(list
            .items()
            .into_iter()
            .find(|item| field_id(item, "id") == Some(id)))
      },
      Ok(response) => {
         write(Level::Info, &format!("reply-chain: loading a message answered {}", response.status));
         if response.status == 429 { Err(()) } else { Ok(None) }
      },
      Err(err) => {
         write(Level::Info, &format!("reply-chain: loading a message: {}", err.name()));
         if matches!(err, RequestError::NoSessionYet) { Err(()) } else { Ok(None) }
      },
   }
}

async fn walk(message: &Message) -> (Vec<Entry>, Ending) {
   let own_json = message.json();
   let start_id = message.id().unwrap_or(0);
   let start_channel = message.channel().unwrap_or(0);
   let mut start = entry_from(&own_json, start_id, start_channel);
   start.is_start = true;
   if start.author == "Unknown user"
      && let Some(name) = message.author().and_then(|author| author.username())
   {
      start.author = name;
   }
   let mut next = parent_in_json(&own_json, start_channel).or_else(|| {
      message.reply_to().map(|id| {
         Next {
            id,
            channel: start_channel,
            preloaded: None,
         }
      })
   });
   if let Some(step) = next.as_mut()
      && step.preloaded.is_none()
      && let Some(parent) = message.referenced()
   {
      step.preloaded = Some(parent.json());
   }
   let mut entries = vec![start];
   let mut seen = HashSet::from([start_id]);
   let mut warned = false;
   let mut ending = Ending::Complete;
   while let Some(step) = next.take() {
      if entries.len() > MOST_STEPS {
         ending = Ending::TooLong;
         break;
      }
      if !seen.insert(step.id) {
         break;
      }
      let json = match step.preloaded {
         Some(json) => Some(json),
         None => match from_cache_or_api(step.id, step.channel, &mut warned).await {
            Ok(json) => json,
            Err(()) => None,
         },
      };
      let Some(json) = json else {
         ending = Ending::Missing;
         break;
      };
      let entry = entry_from(&json, step.id, step.channel);
      next = parent_in_json(&json, entry.channel);
      entries.push(entry);
   }
   entries.reverse();
   (entries, ending)
}

fn when(id: u64) -> String {
   let at = clock::snowflake_ms(id);
   if clock::date(at) == clock::date(now()) {
      clock::time(at)
   } else {
      clock::full(at)
   }
}

fn entry_card(index: usize, entry: &Entry) -> Option<Node> {
   let card = kit::card(None, None)?;
   let head = kit::row(0, Space::Sm)?;
   kit::add(&head, kit::text(&entry.author, TextStyle::Label));
   kit::add(&head, kit::text(&when(entry.id), TextStyle::Muted));
   if entry.is_start {
      kit::add(&head, kit::text("This message", TextStyle::Muted));
   }
   kit::add(&card, Some(head));
   if !entry.text.is_empty() {
      kit::add(&card, kit::text(&entry.text, TextStyle::Body));
   }
   if !entry.extras.is_empty() {
      kit::add(&card, kit::text(&entry.extras.join(" "), TextStyle::Muted));
   }
   let buttons = kit::row(0, Space::Sm)?;
   let tag = JUMP + u32::try_from(index).unwrap_or(0);
   kit::add(&buttons, kit::button(tag, "Jump", ButtonStyle::Secondary));
   kit::add(&card, Some(buttons));
   Some(card)
}

fn show(entries: &[Entry], ending: &Ending, guild: Option<u64>) -> Option<()> {
   let root = kit::column(0, Space::Sm)?;
   match ending {
      Ending::Missing => kit::add(
         &root,
         kit::text("The rest of the chain was deleted or could not be loaded", TextStyle::Muted),
      ),
      Ending::TooLong => kit::add(
         &root,
         kit::text(
            &format!("The chain goes back further. Only the last {MOST_STEPS} replies are shown"),
            TextStyle::Muted,
         ),
      ),
      Ending::Complete => {},
   }
   for (index, entry) in entries.iter().enumerate() {
      kit::add(&root, entry_card(index, entry));
   }
   let footer = kit::row(0, Space::Sm)?;
   kit::add(&footer, kit::button(CLOSE, "Close", ButtonStyle::Secondary));
   let mounted = open_dialog(
      &Dialog {
         title:    "Reply chain".to_owned(),
         subtitle: Some(match entries.len() {
            1 => "1 message".to_owned(),
            count => format!("{count} messages, oldest first"),
         }),
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )
   .inspect_err(|err| write(Level::Warn, &format!("reply-chain: dialog: {}", err.name())))
   .ok()?;
   SHOWN.set(Some(Shown {
      _mounted: mounted,
      _nodes: vec![root, footer],
      guild,
      targets: entries.iter().map(|entry| (entry.channel, entry.id)).collect(),
   }));
   Some(())
}

fn jump(index: usize) {
   let Some((guild, channel, id)) = SHOWN.with_borrow(|shown| {
      let shown = shown.as_ref()?;
      let (channel, id) = *shown.targets.get(index)?;
      Some((shown.guild, channel, id))
   }) else {
      toast("That message is no longer listed");
      return;
   };
   match open_message(guild, channel, id) {
      Ok(()) => {
         toast("Jumping to the message");
         SHOWN.set(None);
      },
      Err(NavigationError::TooFast) => toast("One moment, still jumping"),
      Err(NavigationError::NotOnThisPlatform) => toast("Jumping is not available on this device"),
      Err(err) => {
         write(Level::Warn, &format!("reply-chain: jump: {}", err.name()));
         toast("That message could not be opened");
      },
   }
}

fn is_reply(message: &Message) -> bool {
   message.reply_to().is_some()
      || message.referenced().is_some()
      || message
         .json()
         .get("message_reference")
         .is_some_and(|reference| reference.get("type").and_then(|kind| kind.unsigned()).unwrap_or(0) != 1)
}

struct ReplyChain;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read, navigation],
   description: "Adds a Show reply chain message action that lays out the whole conversation a reply belongs to, oldest first, with a jump button for each message",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReplyChain {
   async fn init() -> Result<(), String> {
      let action = add_message_action(ROW, &MessageAction {
         row:         Choice {
            label:  "Show reply chain".to_owned(),
            icon:   Some(Icon::Mana("Link".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      is_reply(message)
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      if !is_reply(message) {
         toast("This message is not a reply");
         return;
      }
      let (entries, ending) = walk(message).await;
      if entries.len() < 2 && matches!(ending, Ending::Missing) {
         toast("The message this replies to was deleted or could not be loaded");
         return;
      }
      SHOWN.set(None);
      if show(&entries, &ending, message.guild()).is_none() {
         toast("The reply chain could not be opened");
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (CLOSE, Event::Press) | (_, Event::Dismissed) => SHOWN.set(None),
         (tag, Event::Press) if tag >= JUMP => {
            if let Ok(index) = usize::try_from(tag - JUMP) {
               jump(index);
            }
         },
         _ => {},
      }
   }
}
