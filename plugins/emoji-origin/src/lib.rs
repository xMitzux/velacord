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
   app::{
      self,
      Level,
   },
   build,
   data::Kind,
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
   rest,
   screen::{
      self,
      Dialog,
      DialogSize,
   },
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Part,
      Picture,
      Touch,
   },
};

const ROW: u32 = 1;
const CLOSE: u32 = 2;
const COPY_LINK: u32 = 100;
const MOST_ITEMS: usize = 30;
const MOST_LOOKUPS: usize = 10;
const PICTURE_SIZE: u32 = 48;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Seen {
   Text,
   Reaction,
}

struct CustomEmoji {
   id:       u64,
   name:     String,
   animated: bool,
   seen:     Seen,
}

struct Sticker {
   id:     u64,
   name:   String,
   format: u8,
}

enum Item {
   Emoji(CustomEmoji),
   Sticker(Sticker),
}

impl Item {
   const fn id(&self) -> u64 {
      match self {
         Self::Emoji(emoji) => emoji.id,
         Self::Sticker(sticker) => sticker.id,
      }
   }
}

enum Origin {
   Member(String),
   Outside(Option<String>),
   App(Option<String>),
   Standard,
   Unknown,
}

impl Origin {
   fn line(&self) -> String {
      match self {
         Self::Member(server) => format!("From {server}, you are a member"),
         Self::Outside(Some(server)) => format!("From {server}, a server you are not in"),
         Self::Outside(None) => "From a server you are not in".to_owned(),
         Self::App(Some(app)) => format!("Belongs to the app {app}"),
         Self::App(None) => "Belongs to an app".to_owned(),
         Self::Standard => "A sticker made by Discord".to_owned(),
         Self::Unknown => "Where it comes from could not be found out".to_owned(),
      }
   }
}

struct Shown {
   _mounted: screen::Shown,
   _nodes:   Vec<Node>,
   links:    Vec<String>,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn snowflake_of(value: &Tree) -> Option<u64> {
   value.as_id().or_else(|| value.as_text()?.parse().ok())
}

fn emojis_in_text(content: &str) -> Vec<(u64, String, bool)> {
   let mut found = Vec::new();
   let mut rest = content;
   while let Some(open) = rest.find('<') {
      rest = &rest[open + 1..];
      let Some(close) = rest.find('>') else {
         break;
      };
      let inside = &rest[..close];
      let (animated, body) = match inside.strip_prefix("a:") {
         Some(body) => (true, body),
         None => (false, inside.strip_prefix(':').unwrap_or("")),
      };
      if let Some((name, id)) = body.split_once(':')
         && (2..=32).contains(&name.len())
         && name
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || letter == '_')
         && let Ok(id) = id.parse::<u64>()
      {
         found.push((id, name.to_owned(), animated));
         rest = &rest[close + 1..];
      }
   }
   found
}

fn collect(message: &Message) -> Vec<Item> {
   let mut seen = HashSet::new();
   let mut items = Vec::new();
   for (id, name, animated) in emojis_in_text(&message.content().unwrap_or_default()) {
      if seen.insert(id) {
         items.push(Item::Emoji(CustomEmoji {
            id,
            name,
            animated,
            seen: Seen::Text,
         }));
      }
   }
   for sticker in message
      .list("sticker_items")
      .iter()
      .filter_map(menus::Sticker::of)
   {
      if seen.insert(sticker.id) {
         items.push(Item::Sticker(Sticker {
            id:     sticker.id,
            name:   sticker.name,
            format: sticker.format,
         }));
      }
   }
   let reactions = message.list("reactions");
   for reaction in reactions {
      let Some(emoji) = reaction.at("emoji") else {
         continue;
      };
      let Some(id) = emoji.at("id").as_ref().and_then(snowflake_of) else {
         continue;
      };
      if seen.insert(id) {
         items.push(Item::Emoji(CustomEmoji {
            id,
            name: emoji.text("name").unwrap_or_else(|| "emoji".to_owned()),
            animated: emoji.truth("animated").unwrap_or(false),
            seen: Seen::Reaction,
         }));
      }
   }
   items.truncate(MOST_ITEMS);
   items
}

fn has_any(message: &Message) -> bool {
   if !message.list("sticker_items").is_empty() {
      return true;
   }
   if !emojis_in_text(&message.content().unwrap_or_default()).is_empty() {
      return true;
   }
   message.list("reactions").iter().any(|reaction| {
      reaction
         .at("emoji")
         .and_then(|emoji| emoji.at("id"))
         .as_ref()
         .and_then(snowflake_of)
         .is_some()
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

async fn first_cell(query: &str, args: Vec<String>) -> Option<String> {
   match past::ask(query.to_owned(), args).await {
      Ok(found) => cell_text(found.rows.first()?.first()),
      Err(err) => {
         app::log(Level::Debug, &format!("emoji-origin: cache: {err}"));
         None
      },
   }
}

async fn server_name(guild: u64) -> Option<String> {
   let key = format!("{guild:020}");
   first_cell(
      "SELECT coalesce(json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name')) FROM guilds WHERE k = ? LIMIT 1",
      vec![key],
   )
   .await
}

async fn cached_owner(table: &str, field: &str, id: u64) -> Option<u64> {
   let in_list = format!(
      "SELECT t.k FROM {table} t, json_each(CAST(t.v AS TEXT)) item \
       WHERE CAST(json_extract(item.value, '$.id') AS TEXT) = ? LIMIT 1"
   );
   if let Some(key) = first_cell(&in_list, vec![id.to_string()]).await {
      return key.trim_start_matches('0').parse().ok();
   }
   let in_guild = format!(
      "SELECT g.k FROM guilds g, json_each(json_extract(CAST(g.v AS TEXT), '$.{field}')) item \
       WHERE CAST(json_extract(item.value, '$.id') AS TEXT) = ? LIMIT 1"
   );
   first_cell(&in_guild, vec![id.to_string()])
      .await
      .and_then(|key| key.trim_start_matches('0').parse().ok())
}

async fn member_origin(owner: u64) -> Origin {
   let name = server_name(owner)
      .await
      .unwrap_or_else(|| "one of your servers".to_owned());
   Origin::Member(name)
}

enum Asked {
   Answer(Tree),
   Missing,
   Stop,
}

async fn ask(path: String) -> Asked {
   match rest::get(path.clone()).await {
      Ok(response) if response.status == 200 => {
         response.body.tree().map_or(Asked::Missing, Asked::Answer)
      },
      Ok(response) if response.status == 429 => Asked::Stop,
      Ok(response) => {
         app::log(
            Level::Debug,
            &format!("emoji-origin: {path} answered {}", response.status),
         );
         Asked::Missing
      },
      Err(Trouble::NotReady) => Asked::Stop,
      Err(err) => {
         app::log(
            Level::Debug,
            &format!("emoji-origin: {path}: {}", err.name()),
         );
         Asked::Missing
      },
   }
}

fn named(value: Option<Tree>) -> Option<String> {
   value?
      .at("name")?
      .as_text()
      .filter(|name| !name.trim().is_empty())
}

async fn emoji_origin(id: u64, lookups: &mut usize) -> Origin {
   if let Some(owner) = cached_owner("guild_emojis", "emojis", id).await {
      return member_origin(owner).await;
   }
   if *lookups == 0 {
      return Origin::Outside(None);
   }
   *lookups -= 1;
   match ask(format!("/emojis/{id}/source")).await {
      Asked::Answer(source) => {
         let kind = source.text("type").unwrap_or_default();
         if kind.eq_ignore_ascii_case("APPLICATION") {
            return Origin::App(named(source.at("application")));
         }
         let guild = source.at("guild");
         if let Some(owner) = guild
            .as_ref()
            .and_then(|guild| guild.at("id"))
            .as_ref()
            .and_then(snowflake_of)
            && server_name(owner).await.is_some()
         {
            return member_origin(owner).await;
         }
         Origin::Outside(named(guild))
      },
      Asked::Missing => Origin::Outside(None),
      Asked::Stop => {
         *lookups = 0;
         Origin::Outside(None)
      },
   }
}

async fn sticker_origin(id: u64, lookups: &mut usize) -> Origin {
   if let Some(owner) = cached_owner("guild_stickers", "stickers", id).await {
      return member_origin(owner).await;
   }
   if *lookups == 0 {
      return Origin::Unknown;
   }
   *lookups -= 1;
   match ask(format!("/stickers/{id}")).await {
      Asked::Answer(sticker) => {
         if sticker
            .at("pack_id")
            .is_some_and(|pack| pack.sort() != Kind::Nothing)
         {
            return Origin::Standard;
         }
         let Some(owner) = sticker.at("guild_id").as_ref().and_then(snowflake_of) else {
            return Origin::Unknown;
         };
         if let Some(name) = server_name(owner).await {
            return Origin::Member(name);
         }
         if *lookups == 0 {
            return Origin::Outside(None);
         }
         *lookups -= 1;
         match ask(format!("/stickers/{id}/guild")).await {
            Asked::Answer(guild) => Origin::Outside(named(Some(guild))),
            _ => Origin::Outside(None),
         }
      },
      Asked::Missing => Origin::Unknown,
      Asked::Stop => {
         *lookups = 0;
         Origin::Unknown
      },
   }
}

fn emoji_link(emoji: &CustomEmoji) -> String {
   let ending = if emoji.animated { "gif" } else { "png" };
   format!("https://cdn.discordapp.com/emojis/{}.{ending}", emoji.id)
}

fn sticker_link(sticker: &Sticker) -> String {
   let ending = if sticker.format == menus::Sticker::GIF {
      "gif"
   } else {
      "png"
   };
   format!(
      "https://media.discordapp.net/stickers/{}.{ending}",
      sticker.id
   )
}

const fn format_name(format: u8) -> &'static str {
   match format {
      menus::Sticker::APNG => "Animated picture (APNG)",
      menus::Sticker::LOTTIE => "Animation (Lottie)",
      menus::Sticker::GIF => "Animated GIF",
      _ => "Picture (PNG)",
   }
}

fn picture(url: &str) -> Option<Node> {
   Node::new(
      0,
      &Part::Picture(Picture {
         url:    url.to_owned(),
         width:  PICTURE_SIZE,
         height: PICTURE_SIZE,
      }),
   )
   .ok()
}

fn item_card(index: usize, item: &Item, origin: &Origin) -> Option<(Node, String)> {
   let (title, link, preview, facts) = match item {
      Item::Emoji(emoji) => {
         let link = emoji_link(emoji);
         let mut facts = vec![format!(
            "Animated: {}",
            if emoji.animated { "yes" } else { "no" }
         )];
         if emoji.seen == Seen::Reaction {
            facts.push("Used as a reaction".to_owned());
         }
         (
            format!(":{}:", emoji.name),
            link.clone(),
            Some(format!("{link}?size=96")),
            facts,
         )
      },
      Item::Sticker(sticker) => {
         let link = sticker_link(sticker);
         let preview =
            (sticker.format != menus::Sticker::LOTTIE).then(|| format!("{link}?size=160"));
         let facts = vec![format!("Sticker, {}", format_name(sticker.format))];
         (sticker.name.clone(), link, preview, facts)
      },
   };
   let card = build::card(None, None)?;
   let head = build::row(0, Gap::Medium)?;
   if let Some(preview) = preview {
      build::add(&head, picture(&preview));
   }
   let words = build::column(0, Gap::Tiny)?;
   build::add(&words, build::text(&title, Lettering::Title));
   build::add(&words, build::text(&origin.line(), Lettering::Label));
   head.put(&words, None);
   build::add(&card, Some(head));
   build::add(
      &card,
      build::text(&format!("ID: {}", item.id()), Lettering::Quiet),
   );
   for fact in facts {
      build::add(&card, build::text(&fact, Lettering::Normal));
   }
   build::add(
      &card,
      build::text(
         &format!("Created {}", clock::date(clock::snowflake_ms(item.id()))),
         Lettering::Normal,
      ),
   );
   let buttons = build::row(0, Gap::Small)?;
   let tag = COPY_LINK + u32::try_from(index).unwrap_or(0);
   build::add(
      &buttons,
      build::button(tag, "Copy link", ButtonLook::Second),
   );
   build::add(&card, Some(buttons));
   Some((card, link))
}

fn show(items: &[Item], origins: &[Origin]) -> Option<()> {
   let root = build::column(0, Gap::Medium)?;
   let mut links = Vec::new();
   for (index, (item, origin)) in items.iter().zip(origins).enumerate() {
      match item_card(index, item, origin) {
         Some((card, link)) => {
            root.put(&card, None);
            links.push(link);
         },
         None => links.push(String::new()),
      }
   }
   build::add(
      &root,
      build::text(
         "Servers you are in are known from this device. Others are asked from Discord when possible.",
         Lettering::Quiet,
      ),
   );
   let footer = build::row(0, Gap::Small)?;
   build::add(&footer, build::button(CLOSE, "Close", ButtonLook::Second));
   let count = items.len();
   let subtitle = if count == 1 {
      "1 emoji or sticker".to_owned()
   } else {
      format!("{count} emojis and stickers")
   };
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Emoji details".to_owned(),
         subtitle: Some(subtitle),
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )
   .inspect_err(|err| app::warn(&format!("emoji-origin: dialog: {}", err.name())))
   .ok()?;
   SHOWN.set(Some(Shown {
      _mounted: mounted,
      _nodes: vec![root, footer],
      links,
   }));
   Some(())
}

struct EmojiOrigin;

#[velacord_sdk::plugin(
   description: "Adds an Emoji details message action that shows where custom emojis, stickers and reactions come from and when they were made",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for EmojiOrigin {
   async fn start() -> Result<(), String> {
      let action = menus::add(ROW, Menu::Message, &Row {
         face:       Choice {
            label:  "Emoji details".to_owned(),
            icon:   Some(Icon::Named("EmojiGrinningFaceWithBigEyes".to_owned())),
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
      has_any(message)
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let items = collect(message);
      if items.is_empty() {
         screen::toast("This message has no custom emojis or stickers");
         return;
      }
      screen::toast("Looking up where they come from");
      let mut lookups = MOST_LOOKUPS;
      let mut origins = Vec::with_capacity(items.len());
      for item in &items {
         let origin = match item {
            Item::Emoji(emoji) => emoji_origin(emoji.id, &mut lookups).await,
            Item::Sticker(sticker) => sticker_origin(sticker.id, &mut lookups).await,
         };
         origins.push(origin);
      }
      SHOWN.set(None);
      if show(&items, &origins).is_none() {
         screen::toast("The emoji details could not be opened");
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (CLOSE, Touch::Pressed) | (_, Touch::Closed) => SHOWN.set(None),
         (tag, Touch::Pressed) if tag >= COPY_LINK => {
            let link = SHOWN.with_borrow(|shown| {
               shown
                  .as_ref()?
                  .links
                  .get(usize::try_from(tag - COPY_LINK).ok()?)
                  .cloned()
            });
            match link {
               Some(link) => {
                  screen::copy(&link);
                  screen::toast("Link copied");
               },
               None => screen::toast("That link is no longer available"),
            }
         },
         _ => {},
      }
   }
}
