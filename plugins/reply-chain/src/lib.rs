mod clock;
use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Tree,
   Trouble,
   app,
   build,
   data::Kind,
   menus::{
      self,
      Choice,
      Menu,
      Row,
   },
   past,
   rest,
   screen::{
      self,
      Dialog,
      DialogSize,
   },
   travel,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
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
   preloaded: Option<Tree>,
}

enum Ending {
   Complete,
   Missing,
   TooLong,
}

struct Shown {
   _mounted: screen::Shown,
   _nodes:   Vec<Node>,
   guild:    Option<u64>,
   targets:  Vec<(u64, u64)>,
}

thread_local! {
   static ACTION: RefCell<Option<menus::Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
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
   let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= LONGEST_TEXT {
      return flat;
   }
   let cut = flat.chars().take(LONGEST_TEXT).collect::<String>();
   format!("{}…", cut.trim_end())
}

fn count(value: &Tree, key: &str) -> usize {
   value.field(key).map(|list| list.items().len()).unwrap_or(0)
}

fn entry_from(json: &Tree, id: u64, channel: u64) -> Entry {
   let author = json.at("author");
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

fn parent_in_json(json: &Tree, channel: u64) -> Option<Next> {
   let reference = json.at("message_reference")?;
   let kind = reference.id("type").unwrap_or(0);
   if kind == 1 {
      return None;
   }
   let id = field_id(&reference, "message_id")?;
   let preloaded = json
      .at("referenced_message")
      .filter(|parent| parent.sort() == Kind::Object);
   Some(Next {
      id,
      channel: field_id(&reference, "channel_id").unwrap_or(channel),
      preloaded,
   })
}

async fn from_cache_or_api(id: u64, channel: u64, warned: &mut bool) -> Result<Option<Tree>, ()> {
   if let Some(message) = past::message(id).await {
      return Ok(Some(message));
   }
   if !*warned {
      screen::toast("Loading the reply chain");
      *warned = true;
   }
   let path = format!("/channels/{channel}/messages?around={id}&limit=1");
   match rest::get(path).await {
      Ok(response) if response.status == 200 => {
         let Some(list) = response.body.tree() else {
            return Ok(None);
         };
         Ok(list
            .items()
            .into_iter()
            .find(|item| field_id(item, "id") == Some(id)))
      },
      Ok(response) => {
         app::note(&format!(
            "reply-chain: loading a message answered {}",
            response.status
         ));
         if response.status == 429 {
            Err(())
         } else {
            Ok(None)
         }
      },
      Err(err) => {
         app::note(&format!("reply-chain: loading a message: {}", err.name()));
         if matches!(err, Trouble::NotReady) {
            Err(())
         } else {
            Ok(None)
         }
      },
   }
}

async fn walk(message: &Message) -> (Vec<Entry>, Ending) {
   let own_json = message;
   let start_id = message.id("id").unwrap_or(0);
   let start_channel = message.channel().unwrap_or(0);
   let mut start = entry_from(&own_json, start_id, start_channel);
   start.is_start = true;
   if start.author == "Unknown user"
      && let Some(name) = message.text("author/username")
   {
      start.author = name;
   }
   let mut next = parent_in_json(&own_json, start_channel).or_else(|| {
      message.replies_to().map(|id| {
         Next {
            id,
            channel: start_channel,
            preloaded: None,
         }
      })
   });
   if let Some(step) = next.as_mut()
      && step.preloaded.is_none()
      && let Some(parent) = message.at("referenced_message")
   {
      step.preloaded = Some(parent);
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
         None => {
            match from_cache_or_api(step.id, step.channel, &mut warned).await {
               Ok(json) => json,
               Err(()) => None,
            }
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
   if clock::date(at) == clock::date(app::clock()) {
      clock::time(at)
   } else {
      clock::full(at)
   }
}

fn entry_card(index: usize, entry: &Entry) -> Option<Node> {
   let card = build::card(None, None)?;
   let head = build::row(0, Gap::Small)?;
   build::add(&head, build::text(&entry.author, Lettering::Label));
   build::add(&head, build::text(&when(entry.id), Lettering::Quiet));
   if entry.is_start {
      build::add(&head, build::text("This message", Lettering::Quiet));
   }
   build::add(&card, Some(head));
   if !entry.text.is_empty() {
      build::add(&card, build::text(&entry.text, Lettering::Normal));
   }
   if !entry.extras.is_empty() {
      build::add(
         &card,
         build::text(&entry.extras.join(" "), Lettering::Quiet),
      );
   }
   let buttons = build::row(0, Gap::Small)?;
   let tag = JUMP + u32::try_from(index).unwrap_or(0);
   build::add(&buttons, build::button(tag, "Jump", ButtonLook::Second));
   build::add(&card, Some(buttons));
   Some(card)
}

fn show(entries: &[Entry], ending: &Ending, guild: Option<u64>) -> Option<()> {
   let root = build::column(0, Gap::Small)?;
   match ending {
      Ending::Missing => {
         build::add(
            &root,
            build::text(
               "The rest of the chain was deleted or could not be loaded",
               Lettering::Quiet,
            ),
         )
      },
      Ending::TooLong => {
         build::add(
            &root,
            build::text(
               &format!(
                  "The chain goes back further. Only the last {MOST_STEPS} replies are shown"
               ),
               Lettering::Quiet,
            ),
         )
      },
      Ending::Complete => {},
   }
   for (index, entry) in entries.iter().enumerate() {
      build::add(&root, entry_card(index, entry));
   }
   let footer = build::row(0, Gap::Small)?;
   build::add(&footer, build::button(CLOSE, "Close", ButtonLook::Second));
   let mounted = screen::open_dialog(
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
   .inspect_err(|err| app::warn(&format!("reply-chain: dialog: {}", err.name())))
   .ok()?;
   SHOWN.set(Some(Shown {
      _mounted: mounted,
      _nodes: vec![root, footer],
      guild,
      targets: entries
         .iter()
         .map(|entry| (entry.channel, entry.id))
         .collect(),
   }));
   Some(())
}

fn jump(index: usize) {
   let Some((guild, channel, id)) = SHOWN.with_borrow(|shown| {
      let shown = shown.as_ref()?;
      let (channel, id) = *shown.targets.get(index)?;
      Some((shown.guild, channel, id))
   }) else {
      screen::toast("That message is no longer listed");
      return;
   };
   match travel::to_message(guild, channel, id) {
      Ok(()) => {
         screen::toast("Jumping to the message");
         SHOWN.set(None);
      },
      Err(Trouble::TooSoon) => screen::toast("One moment, still jumping"),
      Err(Trouble::OtherSystem) => screen::toast("Jumping is not available on this device"),
      Err(err) => {
         app::warn(&format!("reply-chain: jump: {}", err.name()));
         screen::toast("That message could not be opened");
      },
   }
}

fn is_reply(message: &Message) -> bool {
   message.replies_to().is_some()
      || message.at("referenced_message").is_some()
      || message
         .at("message_reference")
         .is_some_and(|reference| reference.id("type").unwrap_or(0) != 1)
}

struct ReplyChain;

#[velacord_sdk::plugin(
   description: "Adds a Show reply chain message action that lays out the whole conversation a reply belongs to, oldest first, with a jump button for each message",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReplyChain {
   async fn start() -> Result<(), String> {
      let action = menus::add(ROW, Menu::Message, &Row {
         face:       Choice {
            label:  "Show reply chain".to_owned(),
            icon:   Some(Icon::Named("Link".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      is_reply(message)
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      if !is_reply(message) {
         screen::toast("This message is not a reply");
         return;
      }
      let (entries, ending) = walk(message).await;
      if entries.len() < 2 && matches!(ending, Ending::Missing) {
         screen::toast("The message this replies to was deleted or could not be loaded");
         return;
      }
      SHOWN.set(None);
      if show(&entries, &ending, message.guild()).is_none() {
         screen::toast("The reply chain could not be opened");
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (CLOSE, Touch::Pressed) | (_, Touch::Closed) => SHOWN.set(None),
         (tag, Touch::Pressed) if tag >= JUMP => {
            if let Ok(index) = usize::try_from(tag - JUMP) {
               jump(index);
            }
         },
         _ => {},
      }
   }
}
