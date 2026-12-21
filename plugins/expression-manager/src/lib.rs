use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use velacord::plugin::{
   discord_write::{
      RequestError,
      Response,
      UploadRequest,
      Write,
      WriteMethod,
      send,
      upload,
   },
   entities::{
      Message,
      StickerFormat,
      StickerItem,
   },
   host::current_user,
   http::{
      Method,
      Request,
      fetch,
   },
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
      Choice,
      Component,
      Dialog,
      DialogSize,
      EmojiAction,
      Input,
      InputStyle,
      MessageAction,
      Mounted,
      Node,
      PickedEmoji,
      Space,
      Stack,
      StickerAction,
      UiError,
      add_emoji_action,
      add_message_action,
      add_sticker_action,
      choose,
      copy,
      open_dialog,
      toast,
   },
};

const CLONE_EMOJI: u32 = 0;
const CLONE_STICKER: u32 = 1;
const COPY_LINK: u32 = 2;
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const NO_EMOJI_SLOTS: u64 = 30_008;
const NO_STICKER_SLOTS: u64 = 30_039;
const FILE_TOO_BIG: u64 = 50_045;
const FILE_INVALID: u64 = 50_046;
const STICKER_LIMIT: usize = 512 * 1024;
const STICKER_TAGS: &str = "smile";
const ADMINISTRATOR: u64 = 1 << 3;
const MANAGE_EXPRESSIONS: u64 = 1 << 30;
const CREATE_EXPRESSIONS: u64 = 1 << 43;
const NAME_LENGTH: std::ops::RangeInclusive<usize> = 2..=32;
const STICKER_NAME_LENGTH: std::ops::RangeInclusive<usize> = 2..=30;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Action,
   Part,
   Field,
   Next,
   Cancel,
   Emoji,
   Sticker,
}

#[derive(Clone)]
struct Emoji {
   name:     String,
   id:       u64,
   animated: bool,
}

#[derive(Clone)]
struct Sticker {
   name:   String,
   id:     u64,
   format: StickerFormat,
}

impl Sticker {
   fn ending(&self) -> &'static str {
      match self.format {
         StickerFormat::Lottie => "json",
         StickerFormat::Gif => "gif",
         StickerFormat::Png | StickerFormat::Apng => "png",
      }
   }
}

#[derive(Clone)]
enum Expression {
   Emoji(Emoji),
   Sticker(Sticker),
}

impl Expression {
   fn label(&self) -> String {
      match self {
         Self::Emoji(emoji) => format!(":{}: emoji", emoji.name),
         Self::Sticker(sticker) => format!("{} sticker", sticker.name),
      }
   }

   fn link(&self) -> String {
      match self {
         Self::Emoji(emoji) => emoji_url(emoji),
         Self::Sticker(sticker) => {
            format!(
               "https://media.discordapp.net/stickers/{}.{}?size=320",
               sticker.id,
               sticker.ending()
            )
         },
      }
   }

   fn name(&self) -> &str {
      match self {
         Self::Emoji(emoji) => &emoji.name,
         Self::Sticker(sticker) => &sticker.name,
      }
   }

   fn kind(&self) -> &'static str {
      match self {
         Self::Emoji(_) => "emoji",
         Self::Sticker(_) => "sticker",
      }
   }

   fn called(&self, name: &str) -> String {
      match self {
         Self::Emoji(_) => format!(":{name}:"),
         Self::Sticker(_) => format!("the {name} sticker"),
      }
   }

   fn name_fits(&self, name: &str) -> bool {
      match self {
         Self::Emoji(_) => valid_name(name),
         Self::Sticker(_) => STICKER_NAME_LENGTH.contains(&name.chars().count()),
      }
   }

   fn name_rule(&self) -> &'static str {
      match self {
         Self::Emoji(_) => "Use 2 to 32 letters, numbers or _",
         Self::Sticker(_) => "Use 2 to 30 characters",
      }
   }
}

struct Naming {
   expression: Expression,
   draft:      String,
   _nodes:     Vec<Node>,
   _mounted:   Mounted,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static EMOJI_ACTION: RefCell<Option<EmojiAction>> = const { RefCell::new(None) };
   static STICKER_ACTION: RefCell<Option<StickerAction>> = const { RefCell::new(None) };
   static NAMING: RefCell<Option<Naming>> = const { RefCell::new(None) };
}

fn valid_name(name: &str) -> bool {
   NAME_LENGTH.contains(&name.chars().count())
      && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn emoji_url(emoji: &Emoji) -> String {
   let ending = if emoji.animated { "gif" } else { "png" };
   format!(
      "https://cdn.discordapp.com/emojis/{}.{ending}?size=128&quality=lossless",
      emoji.id
   )
}

fn emojis_in(text: &str) -> Vec<Emoji> {
   let mut found: Vec<Emoji> = Vec::new();
   let mut rest = text;
   while let Some(start) = rest.find('<') {
      rest = &rest[start + 1..];
      let Some(end) = rest.find('>') else {
         break;
      };
      let inside = &rest[..end];
      let (animated, body) = match inside.strip_prefix("a:") {
         Some(body) => (true, body),
         None => (false, inside.strip_prefix(':').unwrap_or("")),
      };
      if let Some((name, id)) = body.split_once(':')
         && !name.is_empty()
         && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
         && let Ok(id) = id.parse::<u64>()
         && !found.iter().any(|known| known.id == id)
      {
         found.push(Emoji {
            name: name.to_owned(),
            id,
            animated,
         });
      }
      rest = &rest[end..];
   }
   found
}

fn expressions(message: &Message) -> Vec<Expression> {
   let mut all = message
      .content()
      .map(|text| emojis_in(&text))
      .unwrap_or_default()
      .into_iter()
      .map(Expression::Emoji)
      .collect::<Vec<_>>();
   all.extend(message.sticker_items().into_iter().map(|sticker| {
      Expression::Sticker(Sticker {
         name:   sticker.name,
         id:     sticker.id,
         format: sticker.format,
      })
   }));
   all
}

fn plain(label: String) -> Choice {
   Choice {
      label,
      icon: None,
      danger: false,
   }
}

async fn pick<T: Clone>(title: &str, items: &[T], label: impl Fn(&T) -> String) -> Option<T> {
   match items {
      [] => None,
      [only] => Some(only.clone()),
      _ => {
         let options = items.iter().map(|item| plain(label(item))).collect();
         let index = choose(Some(title.to_owned()), None, options).await?;
         items.get(usize::try_from(index).ok()?).cloned()
      },
   }
}

fn base64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let first = chunk[0];
      let second = chunk.get(1).copied().unwrap_or(0);
      let third = chunk.get(2).copied().unwrap_or(0);
      let joined = (u32::from(first) << 16) | (u32::from(second) << 8) | u32::from(third);
      let digit = |shift: u32| char::from(BASE64[((joined >> shift) & 63) as usize]);
      out.push(digit(18));
      out.push(digit(12));
      out.push(if chunk.len() > 1 { digit(6) } else { '=' });
      out.push(if chunk.len() > 2 { digit(0) } else { '=' });
   }
   out
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

fn id_of(value: &Value) -> Option<u64> {
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

fn bits(value: Option<Value>) -> u64 {
   value
      .and_then(|value| value.text().and_then(|text| text.parse().ok()).or_else(|| value.unsigned()))
      .unwrap_or(0)
}

async fn can_add_emojis(guild: &Value, guild_id: u64, me: u64) -> bool {
   let owner = guild
      .get("properties")
      .and_then(|properties| properties.get("owner_id"))
      .or_else(|| guild.get("owner_id"))
      .as_ref()
      .and_then(id_of);
   if owner == Some(me) {
      return true;
   }
   let member = sql(
      "SELECT CAST(v AS TEXT) FROM members WHERE k = ? LIMIT 1".to_owned(),
      vec![format!("{guild_id:020}:{me:020}")],
   )
   .await
   .ok()
   .and_then(|rows| cell_text(rows.rows.first()?.first()))
   .and_then(|text| Value::parse(&text));
   let held = member
      .and_then(|member| member.get("roles"))
      .map(|roles| roles.items().iter().filter_map(id_of).collect::<Vec<_>>())
      .unwrap_or_default();
   let perms = guild
      .get("roles")
      .map(|roles| roles.items())
      .unwrap_or_default()
      .iter()
      .filter(|role| {
         role.get("id")
            .as_ref()
            .and_then(id_of)
            .is_some_and(|id| id == guild_id || held.contains(&id))
      })
      .fold(0, |perms, role| perms | bits(role.get("permissions")));
   perms & (ADMINISTRATOR | MANAGE_EXPRESSIONS | CREATE_EXPRESSIONS) != 0
}

async fn servers() -> Vec<(u64, String)> {
   let Some(me) = current_user() else {
      return Vec::new();
   };
   let rows = match sql("SELECT k, CAST(v AS TEXT) FROM guilds".to_owned(), Vec::new()).await {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Warn, &format!("expression-manager: servers: {err}"));
         return Vec::new();
      },
   };
   let mut list = Vec::new();
   for row in &rows.rows {
      let Some(id) = cell_text(row.first())
         .and_then(|key| key.rsplit(':').next()?.trim_start_matches('0').parse::<u64>().ok())
      else {
         continue;
      };
      let Some(guild) = cell_text(row.get(1)).and_then(|text| Value::parse(&text)) else {
         continue;
      };
      let Some(name) = guild
         .get("properties")
         .and_then(|properties| properties.get("name"))
         .and_then(|name| name.text())
         .filter(|name| !name.is_empty())
      else {
         continue;
      };
      if can_add_emojis(&guild, id, me).await {
         list.push((id, name));
      }
   }
   list.sort_by_key(|(_, name)| name.to_lowercase());
   list
}

async fn download(url: &str) -> Result<Vec<u8>, String> {
   let response = fetch(Request {
      method:  Method::Get,
      url:     url.to_owned(),
      headers: Vec::new(),
      body:    None,
   })
   .await
   .map_err(String::from)?;
   if response.status != 200 || response.body.is_empty() {
      return Err(format!("the image answered {}", response.status));
   }
   Ok(response.body)
}

fn failure_text(kind: &str, status: u16, body: &str) -> String {
   let code = Value::parse(body)
      .and_then(|error| error.get("code"))
      .and_then(|code| code.unsigned());
   match (status, code) {
      (_, Some(NO_EMOJI_SLOTS)) => "That server has no free emoji slots left".to_owned(),
      (_, Some(NO_STICKER_SLOTS)) => "That server has no free sticker slots left".to_owned(),
      (_, Some(FILE_TOO_BIG)) => format!("This {kind} is too big for Discord"),
      (_, Some(FILE_INVALID)) => format!("Discord could not read the image of this {kind}"),
      (403, _) => format!("You are not allowed to add {kind}s in that server"),
      (429, _) => "Discord asked to slow down. Try again in a minute.".to_owned(),
      (400, _) => format!("Discord did not accept this {kind}"),
      (other, _) => format!("The {kind} could not be added (error {other})"),
   }
}

fn node(tag: Hook, component: &Component) -> Result<Node, UiError> {
   Node::create(tag.into(), component)
}

fn button(tag: Hook, label: &str, style: ButtonStyle) -> Result<Node, UiError> {
   node(tag, &Component::Button(Button {
      label: label.to_owned(),
      icon: None,
      style,
      active: false,
      disabled: false,
   }))
}

fn open_namer(expression: Expression) -> Result<(), UiError> {
   let stack = |align| Stack {
      gap: Space::Sm,
      align,
      wrap: false,
   };
   let root = node(Hook::Part, &Component::Column(stack(Align::Stretch)))?;
   let field = node(Hook::Field, &Component::Input(Input {
      initial:     expression.name().to_owned(),
      placeholder: format!("Name for the {}", expression.kind()),
      style:       InputStyle::Plain,
      multiline:   false,
   }))?;
   root.insert(&field, None);
   let footer = node(Hook::Part, &Component::Row(stack(Align::End)))?;
   let cancel = button(Hook::Cancel, "Cancel", ButtonStyle::Secondary)?;
   let next = button(Hook::Next, "Choose server", ButtonStyle::Primary)?;
   footer.insert(&cancel, None);
   footer.insert(&next, None);
   let mounted = open_dialog(
      &Dialog {
         title:    format!("Clone {}", expression.called(expression.name())),
         subtitle: Some(format!(
            "Keep the name or type a new one. {}.",
            expression.name_rule()
         )),
         size:     DialogSize::Small,
      },
      &root,
      Some(&footer),
   )?;
   NAMING.set(Some(Naming {
      draft: expression.name().to_owned(),
      expression,
      _nodes: vec![root, field, footer, cancel, next],
      _mounted: mounted,
   }));
   Ok(())
}

fn name_sticker(sticker: Sticker) {
   if matches!(sticker.format, StickerFormat::Lottie) {
      toast("This animated sticker can only be added to partnered or verified servers");
      return;
   }
   name_it(Expression::Sticker(sticker));
}

fn name_it(expression: Expression) {
   if let Err(err) = open_namer(expression) {
      write(Level::Warn, &format!("expression-manager: no name window: {}", err.name()));
      toast("The name window could not be opened");
   }
}

async fn finish_naming() {
   let checked = NAMING.with_borrow(|naming| {
      naming.as_ref().map(|naming| {
         let name = naming.draft.trim().to_owned();
         let fits = naming.expression.name_fits(&name);
         (name, fits, naming.expression.name_rule())
      })
   });
   let Some((name, fits, rule)) = checked else {
      return;
   };
   if !fits {
      toast(&format!("{rule} for the name"));
      return;
   }
   let Some(naming) = NAMING.take() else {
      return;
   };
   match naming.expression {
      Expression::Emoji(emoji) => clone_emoji(emoji, name).await,
      Expression::Sticker(sticker) => clone_sticker(sticker, name).await,
   }
}

async fn pick_server(kind: &str, called: &str) -> Option<(u64, String)> {
   let servers = servers().await;
   if servers.is_empty() {
      toast(&format!("You can't add {kind}s in any of your servers"));
      return None;
   }
   let picked = pick(&format!("Add {called} to which server?"), &servers, |(_, name)| {
      name.clone()
   })
   .await;
   if picked.is_none() {
      toast("Nothing was cloned");
   }
   picked
}

fn report(kind: &str, sent: Result<Response, RequestError>, called: &str, server_name: &str) {
   match sent {
      Ok(response) if (200..300).contains(&response.status) => {
         toast(&format!("Added {called} to {server_name}"));
      },
      Ok(response) => toast(&failure_text(kind, response.status, &response.body)),
      Err(err) => {
         write(Level::Warn, &format!("expression-manager: {err:?}"));
         toast("Discord could not be reached");
      },
   }
}

async fn clone_emoji(emoji: Emoji, name: String) {
   let called = format!(":{name}:");
   let Some((server, server_name)) = pick_server("emoji", &called).await else {
      return;
   };
   toast(&format!("Adding {called} to {server_name}"));
   let bytes = match download(&emoji_url(&emoji)).await {
      Ok(bytes) => bytes,
      Err(err) => {
         write(Level::Warn, &format!("expression-manager: {err}"));
         toast("The emoji image could not be downloaded");
         return;
      },
   };
   let kind = if emoji.animated { "gif" } else { "png" };
   let body = format!(
      "{{\"name\":\"{name}\",\"image\":\"data:image/{kind};base64,{}\"}}",
      base64(&bytes)
   );
   let sent = send(Write {
      method: WriteMethod::Post,
      path:   format!("/guilds/{server}/emojis"),
      body:   Some(body),
   })
   .await;
   report("emoji", sent, &called, &server_name);
}

async fn clone_sticker(sticker: Sticker, name: String) {
   let called = format!("the {name} sticker");
   let Some((server, server_name)) = pick_server("sticker", &called).await else {
      return;
   };
   toast(&format!("Adding {called} to {server_name}"));
   let ending = sticker.ending();
   let url = format!("https://media.discordapp.net/stickers/{}.{ending}", sticker.id);
   let bytes = match download(&url).await {
      Ok(bytes) => bytes,
      Err(err) => {
         write(Level::Warn, &format!("expression-manager: {err}"));
         toast("The sticker image could not be downloaded");
         return;
      },
   };
   if bytes.len() > STICKER_LIMIT {
      toast("This sticker is too big. Discord only takes stickers up to 512 KB.");
      return;
   }
   let sent = upload(UploadRequest {
      path:       format!("/guilds/{server}/stickers"),
      fields:     vec![
         ("name".to_owned(), name),
         ("description".to_owned(), String::new()),
         ("tags".to_owned(), STICKER_TAGS.to_owned()),
      ],
      file_field: "file".to_owned(),
      file_name:  format!("sticker.{ending}"),
      file_type:  format!("image/{ending}"),
      file:       bytes,
   })
   .await;
   report("sticker", sent, &called, &server_name);
}

struct ExpressionManager;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, discord_write, http],
   description: "Adds a message menu and emoji and sticker picker menus to copy emojis and stickers into your own servers, under their name or one you pick, and copy emoji or sticker links",
   version: "1.4.0",
   author: "Velacord",
   warning: "Downloads the emoji or sticker from Discord when you copy it, then uploads it to the server you picked. It uses no other site",
   min_velacord: "2026.12.20.2150",
)]
impl Plugin for ExpressionManager {
   async fn init() -> Result<(), String> {
      let action = add_message_action(Hook::Action.into(), &MessageAction {
         row:         Choice {
            label:  "Emojis and stickers".to_owned(),
            icon:   Some(Icon::Mana("EmojiGrinningFaceWithBigEyes".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    vec![
            Choice {
               label:  "Clone emoji to a server".to_owned(),
               icon:   None,
               danger: false,
            },
            Choice {
               label:  "Clone sticker to a server".to_owned(),
               icon:   None,
               danger: false,
            },
            Choice {
               label:  "Copy emoji or sticker link".to_owned(),
               icon:   Some(Icon::Mana("Link".to_owned())),
               danger: false,
            },
         ],
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      match add_emoji_action(Hook::Emoji.into(), &Choice {
         label:  "Clone emoji to a server".to_owned(),
         icon:   Some(Icon::Mana("Copy".to_owned())),
         danger: false,
      }) {
         Ok(action) => EMOJI_ACTION.set(Some(action)),
         Err(err) => {
            write(
               Level::Info,
               &format!("expression-manager: no emoji picker row: {}", err.name()),
            );
         },
      }
      match add_sticker_action(Hook::Sticker.into(), &Choice {
         label:  "Clone sticker to a server".to_owned(),
         icon:   Some(Icon::Mana("Copy".to_owned())),
         danger: false,
      }) {
         Ok(action) => STICKER_ACTION.set(Some(action)),
         Err(err) => {
            write(
               Level::Info,
               &format!("expression-manager: no sticker picker row: {}", err.name()),
            );
         },
      }
      Ok(())
   }

   async fn emoji_action(_tag: Hook, emoji: PickedEmoji) {
      name_it(Expression::Emoji(Emoji {
         name:     emoji.name,
         id:       emoji.id,
         animated: emoji.animated,
      }));
   }

   async fn sticker_action(_tag: Hook, sticker: StickerItem) {
      name_sticker(Sticker {
         name:   sticker.name,
         id:     sticker.id,
         format: sticker.format,
      });
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      !expressions(message).is_empty()
   }

   async fn message_action(_tag: Hook, child: Option<u32>, message: &Message) {
      let all = expressions(message);
      match child {
         Some(CLONE_EMOJI) => {
            let emojis = all
               .into_iter()
               .filter_map(|expression| {
                  match expression {
                     Expression::Emoji(emoji) => Some(emoji),
                     Expression::Sticker(_) => None,
                  }
               })
               .collect::<Vec<_>>();
            if emojis.is_empty() {
               toast("This message has no custom emoji");
               return;
            }
            let Some(emoji) = pick("Which emoji?", &emojis, |emoji| format!(":{}:", emoji.name)).await else {
               toast("Nothing was cloned");
               return;
            };
            name_it(Expression::Emoji(emoji));
         },
         Some(CLONE_STICKER) => {
            let stickers = all
               .into_iter()
               .filter_map(|expression| {
                  match expression {
                     Expression::Sticker(sticker) => Some(sticker),
                     Expression::Emoji(_) => None,
                  }
               })
               .collect::<Vec<_>>();
            if stickers.is_empty() {
               toast("This message has no sticker");
               return;
            }
            let Some(sticker) =
               pick("Which sticker?", &stickers, |sticker| sticker.name.clone()).await
            else {
               toast("Nothing was cloned");
               return;
            };
            name_sticker(sticker);
         },
         Some(COPY_LINK) => {
            match pick("Copy which link?", &all, Expression::label).await {
               Some(expression) => {
                  copy(&expression.link());
                  toast("Link copied");
               },
               None => toast("Nothing was copied"),
            }
         },
         _ => toast("Pick what to do from the menu"),
      }
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      match (tag, event) {
         (Hook::Field, UiEvent::Input(text)) => {
            NAMING.with_borrow_mut(|naming| {
               if let Some(naming) = naming {
                  naming.draft = text;
               }
            });
         },
         (Hook::Field, UiEvent::Submit(text)) => {
            NAMING.with_borrow_mut(|naming| {
               if let Some(naming) = naming {
                  naming.draft = text;
               }
            });
            finish_naming().await;
         },
         (Hook::Next, UiEvent::Press) => finish_naming().await,
         (Hook::Cancel, UiEvent::Press) => {
            if NAMING.take().is_some() {
               toast("Nothing was cloned");
            }
         },
         (_, UiEvent::Dismissed) => {
            NAMING.take();
         },
         _ => {},
      }
   }
}
