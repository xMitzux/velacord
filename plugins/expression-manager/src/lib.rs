use std::cell::RefCell;

use velacord::plugin::{
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   entities::{
      Message,
      StickerFormat,
   },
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
   types::Icon,
   ui::{
      Action,
      Choice,
      MessageAction,
      add_message_action,
      choose,
      copy,
      toast,
   },
};

const CLONE_EMOJI: u32 = 0;
const COPY_LINK: u32 = 1;
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const OUT_OF_SLOTS: u64 = 30_008;

#[derive(Clone)]
struct Emoji {
   name:     String,
   id:       u64,
   animated: bool,
}

#[derive(Clone)]
enum Expression {
   Emoji(Emoji),
   Sticker {
      name:   String,
      id:     u64,
      format: StickerFormat,
   },
}

impl Expression {
   fn label(&self) -> String {
      match self {
         Self::Emoji(emoji) => format!(":{}: emoji", emoji.name),
         Self::Sticker { name, .. } => format!("{name} sticker"),
      }
   }

   fn link(&self) -> String {
      match self {
         Self::Emoji(emoji) => emoji_url(emoji),
         Self::Sticker { id, format, .. } => {
            let ending = match format {
               StickerFormat::Lottie => "json",
               StickerFormat::Gif => "gif",
               StickerFormat::Png | StickerFormat::Apng => "png",
            };
            format!("https://media.discordapp.net/stickers/{id}.{ending}?size=320")
         },
      }
   }
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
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
      Expression::Sticker {
         name:   sticker.name,
         id:     sticker.id,
         format: sticker.format,
      }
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

async fn servers() -> Vec<(u64, String)> {
   let rows = match sql(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.properties.name') FROM guilds".to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Warn, &format!("expression-manager: servers: {err}"));
         return Vec::new();
      },
   };
   let mut list = rows
      .rows
      .iter()
      .filter_map(|row| {
         let id = cell_text(row.first())?
            .rsplit(':')
            .next()?
            .trim_start_matches('0')
            .parse()
            .ok()?;
         let name = cell_text(row.get(1)).filter(|name| !name.is_empty())?;
         Some((id, name))
      })
      .collect::<Vec<_>>();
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

fn failure_text(status: u16, body: &str) -> String {
   let code = Value::parse(body)
      .and_then(|error| error.get("code"))
      .and_then(|code| code.unsigned());
   match (status, code) {
      (_, Some(OUT_OF_SLOTS)) => "That server has no free emoji slots left".to_owned(),
      (403, _) => "You are not allowed to add emojis in that server".to_owned(),
      (429, _) => "Discord asked to slow down. Try again in a minute.".to_owned(),
      (400, _) => "Discord did not accept this emoji".to_owned(),
      (other, _) => format!("The emoji could not be added (error {other})"),
   }
}

async fn clone_emoji(emoji: Emoji) {
   let servers = servers().await;
   if servers.is_empty() {
      toast("No servers found to add the emoji to");
      return;
   }
   let Some((server, server_name)) = pick(
      &format!("Add :{}: to which server?", emoji.name),
      &servers,
      |(_, name)| name.clone(),
   )
   .await
   else {
      toast("Nothing was cloned");
      return;
   };
   toast(&format!("Adding :{}: to {server_name}", emoji.name));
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
      "{{\"name\":\"{}\",\"image\":\"data:image/{kind};base64,{}\"}}",
      emoji.name,
      base64(&bytes)
   );
   let sent = send(Write {
      method: WriteMethod::Post,
      path:   format!("/guilds/{server}/emojis"),
      body:   Some(body),
   })
   .await;
   match sent {
      Ok(response) if (200..300).contains(&response.status) => {
         toast(&format!("Added :{}: to {server_name}", emoji.name));
      },
      Ok(response) => toast(&failure_text(response.status, &response.body)),
      Err(err) => {
         write(Level::Warn, &format!("expression-manager: {err:?}"));
         toast("Discord could not be reached");
      },
   }
}

struct ExpressionManager;

#[velacord_sdk::plugin(
   grants: [gateway, discord_write, http],
   description: "Adds a message menu to copy emojis into your own servers and copy emoji or sticker links",
   version: "1.0.1",
   author: "Velacord",
   warning: "Downloads the emoji from Discord when you copy it, then uploads it to the server you picked. It uses no other site",
)]
impl Plugin for ExpressionManager {
   async fn init() -> Result<(), String> {
      let action = add_message_action(0, &MessageAction {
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
               label:  "Copy emoji or sticker link".to_owned(),
               icon:   Some(Icon::Mana("Link".to_owned())),
               danger: false,
            },
         ],
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      !expressions(message).is_empty()
   }

   async fn message_action(_tag: u32, child: Option<u32>, message: &Message) {
      let all = expressions(message);
      match child {
         Some(CLONE_EMOJI) => {
            let emojis = all
               .into_iter()
               .filter_map(|expression| {
                  match expression {
                     Expression::Emoji(emoji) => Some(emoji),
                     Expression::Sticker { .. } => None,
                  }
               })
               .collect::<Vec<_>>();
            if emojis.is_empty() {
               toast("This message has no custom emoji. Stickers can't be cloned yet.");
               return;
            }
            match pick("Which emoji?", &emojis, |emoji| format!(":{}:", emoji.name)).await {
               Some(emoji) => clone_emoji(emoji).await,
               None => toast("Nothing was cloned"),
            }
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
}
