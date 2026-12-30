use velacord_sdk::{
   Hold,
   Message,
   Spot,
   Tree,
   Trouble,
   app,
   coding,
   emoji,
   menus,
   menus::{
      Choice,
      Menu,
      Row,
   },
   past,
   rest,
   rest::{
      Method,
      Parcel,
   },
   screen,
   screen::{
      Dialog,
      DialogSize,
      Shown,
   },
   view,
   view::{
      Align,
      Button,
      ButtonLook,
      Gap,
      Input,
      InputLook,
      Node,
      Part,
      Stack,
   },
   web,
};

const CLONE_EMOJI: u32 = 0;
const CLONE_STICKER: u32 = 1;
const COPY_ITS_LINK: u32 = 2;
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
   format: u8,
}

impl Sticker {
   fn ending(&self) -> &'static str {
      match self.format {
         menus::Sticker::LOTTIE => "json",
         menus::Sticker::GIF => "gif",
         _ => "png",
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
   _mounted:   Shown,
}

velacord_sdk::memory! {
   NAMING: Option<Naming>;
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
   for emoji in emoji::find(text) {
      if found.iter().all(|known| known.id != emoji.id) {
         found.push(Emoji {
            name:     emoji.name,
            id:       emoji.id,
            animated: emoji.moves,
         });
      }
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
   all.extend(
      message
         .list("sticker_items")
         .iter()
         .filter_map(menus::Sticker::of)
         .map(|sticker| {
            Expression::Sticker(Sticker {
               name:   sticker.name,
               id:     sticker.id,
               format: sticker.format,
            })
         }),
   );
   all
}

async fn pick<T: Clone>(title: &str, items: &[T], label: impl Fn(&T) -> String) -> Option<T> {
   match items {
      [] => None,
      [only] => Some(only.clone()),
      _ => {
         let options = items.iter().map(|item| Choice::new(label(item))).collect();
         let index = screen::ask(Some(title.to_owned()), None, options).await?;
         items.get(usize::try_from(index).ok()?).cloned()
      },
   }
}

async fn can_add_emojis(guild: &Tree, guild_id: u64, me: u64) -> bool {
   let owner = guild
      .at("properties")
      .and_then(|properties| properties.at("owner_id"))
      .or_else(|| guild.at("owner_id"))
      .as_ref()
      .and_then(Tree::as_id);
   if owner == Some(me) {
      return true;
   }
   let member = past::ask(
      "SELECT CAST(v AS TEXT) FROM members WHERE k = ? LIMIT 1".to_owned(),
      vec![format!("{guild_id:020}:{me:020}")],
   )
   .await
   .ok()
   .and_then(|rows| rows.rows.first()?.any_text(0))
   .and_then(|text| Tree::parse(&text));
   let held = member
      .and_then(|member| member.at("roles"))
      .map(|roles| {
         roles
            .items()
            .iter()
            .filter_map(Tree::as_id)
            .collect::<Vec<_>>()
      })
      .unwrap_or_default();
   let perms = guild
      .list("roles")
      .iter()
      .filter(|role| {
         role
            .id("id")
            .is_some_and(|id| id == guild_id || held.contains(&id))
      })
      .fold(0, |perms, role| perms | role.id("permissions").unwrap_or(0));
   perms & (ADMINISTRATOR | MANAGE_EXPRESSIONS | CREATE_EXPRESSIONS) != 0
}

async fn servers() -> Vec<(u64, String)> {
   let Some(me) = app::me() else {
      return Vec::new();
   };
   let rows = match past::ask(
      "SELECT k, CAST(v AS TEXT) FROM guilds".to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         app::warn(&format!("expression-manager: servers: {err}"));
         return Vec::new();
      },
   };
   let mut list = Vec::new();
   for row in &rows.rows {
      let Some(id) = row.any_text(0).and_then(|key| {
         key.rsplit(':')
            .next()?
            .trim_start_matches('0')
            .parse::<u64>()
            .ok()
      }) else {
         continue;
      };
      let Some(guild) = row.tree(1) else {
         continue;
      };
      let Some(name) = guild
         .text("properties/name")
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
   let response = web::fetch(web::Request {
      method:  web::Method::Get,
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
   let code = Tree::parse(body)
      .and_then(|error| error.at("code"))
      .and_then(|code| code.as_id());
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

fn node(tag: Hook, component: &Part) -> Result<Node, Trouble> {
   Node::new(tag.into(), component)
}

fn button(tag: Hook, label: &str, style: ButtonLook) -> Result<Node, Trouble> {
   node(tag, &Part::from(Button::new(label, style)))
}

fn open_namer(expression: Expression) -> Result<(), Trouble> {
   let stack = |align| Stack::new(Gap::Small, align);
   let root = node(Hook::Part, &Part::Column(stack(Align::Stretch)))?;
   let field = node(
      Hook::Field,
      &Part::Input(Input {
         text:       expression.name().to_owned(),
         hint:       format!("Name for the {}", expression.kind()),
         look:       InputLook::Normal,
         many_lines: false,
      }),
   )?;
   root.put(&field, None);
   let footer = node(Hook::Part, &Part::Row(stack(Align::End)))?;
   let cancel = button(Hook::Cancel, "Cancel", ButtonLook::Second)?;
   let next = button(Hook::Next, "Choose server", ButtonLook::Main)?;
   footer.put(&cancel, None);
   footer.put(&next, None);
   let mounted = screen::open_dialog(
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
   if sticker.format == menus::Sticker::LOTTIE {
      screen::toast("This animated sticker can only be added to partnered or verified servers");
      return;
   }
   name_it(Expression::Sticker(sticker));
}

fn name_it(expression: Expression) {
   if let Err(err) = open_namer(expression) {
      app::warn(&format!(
         "expression-manager: no name window: {}",
         err.name()
      ));
      screen::toast("The name window could not be opened");
   }
}

async fn end_naming() {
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
      screen::toast(&format!("{rule} for the name"));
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
      screen::toast(&format!("You can't add {kind}s in any of your servers"));
      return None;
   }
   let picked = pick(
      &format!("Add {called} to which server?"),
      &servers,
      |(_, name)| name.clone(),
   )
   .await;
   if picked.is_none() {
      screen::toast("Nothing was cloned");
   }
   picked
}

fn report(kind: &str, sent: Result<rest::Answer, Trouble>, called: &str, server_name: &str) {
   match sent {
      Ok(response) if (200..300).contains(&response.status) => {
         screen::toast(&format!("Added {called} to {server_name}"));
      },
      Ok(response) => screen::toast(&failure_text(kind, response.status, &response.body.text())),
      Err(err) => {
         app::warn(&format!("expression-manager: {err:?}"));
         screen::toast("Discord could not be reached");
      },
   }
}

async fn clone_emoji(emoji: Emoji, name: String) {
   let called = format!(":{name}:");
   let Some((server, server_name)) = pick_server("emoji", &called).await else {
      return;
   };
   screen::toast(&format!("Adding {called} to {server_name}"));
   let bytes = match download(&emoji_url(&emoji)).await {
      Ok(bytes) => bytes,
      Err(err) => {
         app::warn(&format!("expression-manager: {err}"));
         screen::toast("The emoji image could not be downloaded");
         return;
      },
   };
   let kind = if emoji.animated { "gif" } else { "png" };
   let body = format!(
      "{{\"name\":\"{name}\",\"image\":\"data:image/{kind};base64,{}\"}}",
      coding::base64(&bytes)
   );
   let sent = rest::send(Method::Post, format!("/guilds/{server}/emojis"), Some(body)).await;
   report("emoji", sent, &called, &server_name);
}

async fn clone_sticker(sticker: Sticker, name: String) {
   let called = format!("the {name} sticker");
   let Some((server, server_name)) = pick_server("sticker", &called).await else {
      return;
   };
   screen::toast(&format!("Adding {called} to {server_name}"));
   let ending = sticker.ending();
   let url = format!(
      "https://media.discordapp.net/stickers/{}.{ending}",
      sticker.id
   );
   let bytes = match download(&url).await {
      Ok(bytes) => bytes,
      Err(err) => {
         app::warn(&format!("expression-manager: {err}"));
         screen::toast("The sticker image could not be downloaded");
         return;
      },
   };
   if bytes.len() > STICKER_LIMIT {
      screen::toast("This sticker is too big. Discord only takes stickers up to 512 KB.");
      return;
   }
   let sent = rest::upload(Parcel {
      path:       format!("/guilds/{server}/stickers"),
      fields:     vec![
         ("name".to_owned(), name),
         ("description".to_owned(), String::new()),
         ("tags".to_owned(), STICKER_TAGS.to_owned()),
      ],
      file_field: "file".to_owned(),
      file_kind:  format!("image/{ending}"),
      file:       (format!("sticker.{ending}"), bytes),
   })
   .await;
   report("sticker", sent, &called, &server_name);
}

struct ExpressionManager;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Adds a message menu and emoji and sticker picker menus to copy emojis and stickers into your own servers, under their name or one you pick, and copy emoji or sticker links",
   version: "1.4.0",
   author: "Velacord",
   warning: "Downloads the emoji or sticker from Discord when you copy it, then uploads it to the server you picked. It uses no other site",
)]
impl Plugin for ExpressionManager {
   async fn start() -> Result<(), String> {
      menus::keep(
         Hook::Action,
         Menu::Message,
         Row::new("Emojis and Stickers in Here", "EmojiGrinningFaceWithBigEyes")
            .asking()
            .with(vec![
               Choice::new("Clone emoji to a server"),
               Choice::new("Clone sticker to a server"),
               Choice::new("Copy emoji or sticker link").icon("Link"),
            ]),
      )?;
      menus::add(
         Hook::Emoji,
         Menu::Emoji,
         &Row::of(Choice::new("Clone emoji to a server").icon("Copy")),
      )
      .offer("no emoji picker row");
      menus::add(
         Hook::Sticker,
         Menu::Sticker,
         &Row::of(Choice::new("Clone sticker to a server").icon("Copy")),
      )
      .offer("no sticker picker row");
      Ok(())
   }

   async fn emoji_chosen(_tag: Hook, emoji: menus::Emoji) {
      name_it(Expression::Emoji(Emoji {
         name:     emoji.name,
         id:       emoji.id,
         animated: emoji.moves,
      }));
   }

   async fn sticker_chosen(_tag: Hook, sticker: menus::Sticker) {
      name_sticker(Sticker {
         name:   sticker.name,
         id:     sticker.id,
         format: sticker.format,
      });
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      !expressions(message).is_empty()
   }

   async fn message_chosen(_tag: Hook, child: Option<u32>, message: &Message) {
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
               screen::toast("This message has no custom emoji");
               return;
            }
            let Some(emoji) =
               pick("Which emoji?", &emojis, |emoji| format!(":{}:", emoji.name)).await
            else {
               screen::toast("Nothing was cloned");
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
               screen::toast("This message has no sticker");
               return;
            }
            let Some(sticker) =
               pick("Which sticker?", &stickers, |sticker| sticker.name.clone()).await
            else {
               screen::toast("Nothing was cloned");
               return;
            };
            name_sticker(sticker);
         },
         Some(COPY_ITS_LINK) => {
            match pick("Which link do you want to copy?", &all, Expression::label).await {
               Some(expression) => {
                  screen::copy(&expression.link());
                  screen::toast("Link copied");
               },
               None => screen::toast("Nothing was copied"),
            }
         },
         _ => screen::toast("Pick what to do from the menu"),
      }
   }

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Field, view::Touch::Typed(text)) => {
            NAMING.with_borrow_mut(|naming| {
               if let Some(naming) = naming {
                  naming.draft = text;
               }
            });
         },
         (Hook::Field, view::Touch::Entered(text)) => {
            NAMING.with_borrow_mut(|naming| {
               if let Some(naming) = naming {
                  naming.draft = text;
               }
            });
            end_naming().await;
         },
         (Hook::Next, view::Touch::Pressed) => end_naming().await,
         (Hook::Cancel, view::Touch::Pressed) => {
            if NAMING.take().is_some() {
               screen::toast("Nothing was cloned");
            }
         },
         (_, view::Touch::Closed) => {
            NAMING.take();
         },
         _ => {},
      }
   }
}
