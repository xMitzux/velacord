use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord::plugin::{
   discord::get,
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   host::{
      current_user,
      sleep,
   },
   http::{
      Method as HttpMethod,
      Request as HttpRequest,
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
      MenuAction,
      MenuTarget,
      add_menu_action,
      choose,
      toast,
   },
};

const ADMINISTRATOR: u64 = 1 << 3;
const MANAGE_EXPRESSIONS: u64 = 1 << 30;
const CREATE_EXPRESSIONS: u64 = 1 << 43;
const MOST_SOUND_BYTES: usize = 512 * 1024;
const PAUSE_MS: u32 = 1200;
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

#[derive(Clone)]
struct Sound {
   id:         u64,
   name:       String,
   volume:     f64,
   emoji_id:   Option<u64>,
   emoji_name: Option<String>,
}

struct Server {
   id:   u64,
   name: String,
}

enum Failure {
   NoPermission,
   NoSlots,
   TooBig,
   Download,
   Refused,
   Network,
}

impl Failure {
   const fn sentence(&self) -> &'static str {
      match self {
         Self::NoPermission => "You can't add sounds to that server.",
         Self::NoSlots => "That server has no free sound slots left.",
         Self::TooBig => "The sound file is too big for Discord.",
         Self::Download => "Couldn't download the sound.",
         Self::Refused => "Discord didn't accept the sound.",
         Self::Network => "Couldn't reach Discord.",
      }
   }
}

fn encode_base64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let joined = chunk
         .iter()
         .enumerate()
         .fold(0u32, |acc, (at, byte)| acc | (u32::from(*byte) << (16 - 8 * at)));
      for at in 0..4 {
         if at <= chunk.len() {
            out.push(char::from(BASE64[((joined >> (18 - 6 * at)) & 0x3F) as usize]));
         } else {
            out.push('=');
         }
      }
   }
   out
}

fn quoted(text: &str) -> String {
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for letter in text.chars() {
      match letter {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         '\n' => out.push_str("\\n"),
         '\r' => out.push_str("\\r"),
         '\t' => out.push_str("\\t"),
         other if u32::from(other) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(other))),
         other => out.push(other),
      }
   }
   out.push('"');
   out
}

fn number(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value
      .unsigned()
      .or_else(|| value.text().and_then(|text| text.parse().ok()))
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

async fn sounds_of(guild: u64) -> Result<Vec<Sound>, &'static str> {
   let response = get(format!("/guilds/{guild}/soundboard-sounds"))
      .await
      .map_err(|_| "Couldn't reach Discord to load the sounds")?;
   if !(200..300).contains(&response.status) {
      return Err("Couldn't load this server's sounds");
   }
   let body = Value::parse(&response.body).ok_or("Couldn't read this server's sounds")?;
   let list = body.get("items").unwrap_or(body);
   Ok(list
      .items()
      .into_iter()
      .filter_map(|item| {
         Some(Sound {
            id:         number(item.get("sound_id"))?,
            name:       item.get("name")?.text()?,
            volume:     item.get("volume").and_then(|volume| volume.number()).unwrap_or(1.0),
            emoji_id:   number(item.get("emoji_id")),
            emoji_name: item.get("emoji_name").and_then(|name| name.text()).filter(|name| !name.is_empty()),
         })
      })
      .collect())
}

fn permissions(roles: &Value, member_roles: &[u64], guild: u64) -> u64 {
   let mut perms = 0;
   for role in roles.items() {
      let Some(id) = number(role.get("id")) else {
         continue;
      };
      if id == guild || member_roles.contains(&id) {
         perms |= number(role.get("permissions")).unwrap_or(0);
      }
   }
   perms
}

async fn my_roles(me: u64) -> HashMap<u64, Vec<u64>> {
   let Ok(rows) = sql(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("%:{me:020}")],
   )
   .await
   else {
      return HashMap::new();
   };
   rows
      .rows
      .iter()
      .filter_map(|row| {
         let key = text_of(row.first())?;
         let guild = key.split(':').next()?.trim_start_matches('0').parse().ok()?;
         let roles = text_of(row.get(1))
            .and_then(|text| Value::parse(&text))
            .map(|list| {
               list.items()
                  .iter()
                  .filter_map(|role| role.unsigned().or_else(|| role.text()?.parse().ok()))
                  .collect()
            })
            .unwrap_or_default();
         Some((guild, roles))
      })
      .collect()
}

async fn target_servers(source: u64) -> Vec<Server> {
   let Some(me) = current_user() else {
      return Vec::new();
   };
   let Ok(rows) = sql(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name'), \
       json_extract(CAST(v AS TEXT), '$.properties.owner_id'), \
       json_extract(CAST(v AS TEXT), '$.owner_id'), \
       json_extract(CAST(v AS TEXT), '$.roles') FROM guilds"
         .to_owned(),
      Vec::new(),
   )
   .await
   else {
      return Vec::new();
   };
   let roles_by_guild = my_roles(me).await;
   let mut servers = rows
      .rows
      .iter()
      .filter_map(|row| {
         let id: u64 = text_of(row.first())?.trim_start_matches('0').parse().ok()?;
         if id == source {
            return None;
         }
         let name = text_of(row.get(1))
            .or_else(|| text_of(row.get(2)))
            .filter(|name| !name.is_empty())?;
         let owner = text_of(row.get(3))
            .or_else(|| text_of(row.get(4)))
            .and_then(|owner| owner.parse::<u64>().ok());
         let allowed = owner == Some(me) || {
            let roles = text_of(row.get(5)).and_then(|text| Value::parse(&text));
            match roles {
               Some(roles) if !roles.items().is_empty() => {
                  let mine = roles_by_guild.get(&id).cloned().unwrap_or_default();
                  let perms = permissions(&roles, &mine, id);
                  perms & (ADMINISTRATOR | MANAGE_EXPRESSIONS | CREATE_EXPRESSIONS) != 0
               },
               _ => true,
            }
         };
         allowed.then_some(Server { id, name })
      })
      .collect::<Vec<_>>();
   servers.sort_by_key(|server| server.name.to_lowercase());
   servers
}

async fn download(sound: u64) -> Result<(Vec<u8>, String), Failure> {
   let response = fetch(HttpRequest {
      method:  HttpMethod::Get,
      url:     format!("https://cdn.discordapp.com/soundboard-sounds/{sound}"),
      headers: Vec::new(),
      body:    None,
   })
   .await
   .map_err(|_| Failure::Download)?;
   if !(200..300).contains(&response.status) || response.body.is_empty() {
      return Err(Failure::Download);
   }
   if response.body.len() > MOST_SOUND_BYTES {
      return Err(Failure::TooBig);
   }
   let kind = response
      .headers
      .iter()
      .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
      .map(|(_, value)| value.split(';').next().unwrap_or_default().trim().to_owned())
      .filter(|kind| kind.starts_with("audio/"))
      .unwrap_or_else(|| {
         if response.body.starts_with(b"OggS") {
            "audio/ogg".to_owned()
         } else {
            "audio/mpeg".to_owned()
         }
      });
   Ok((response.body, kind))
}

async fn upload(target: u64, sound: &Sound) -> Result<(), Failure> {
   let (bytes, kind) = download(sound.id).await?;
   let mut body = format!(
      "{{\"name\":{},\"sound\":\"data:{kind};base64,{}\",\"volume\":{}",
      quoted(&sound.name),
      encode_base64(&bytes),
      sound.volume.clamp(0.0, 1.0)
   );
   if let Some(emoji) = sound.emoji_id {
      body.push_str(&format!(",\"emoji_id\":\"{emoji}\""));
   } else if let Some(name) = sound.emoji_name.as_deref() {
      body.push_str(&format!(",\"emoji_name\":{}", quoted(name)));
   }
   body.push('}');
   for _ in 0..2 {
      let response = send(Write {
         method: WriteMethod::Post,
         path:   format!("/guilds/{target}/soundboard-sounds"),
         body:   Some(body.clone()),
      })
      .await
      .map_err(|_| Failure::Network)?;
      match response.status {
         200..=299 => return Ok(()),
         401 | 403 => return Err(Failure::NoPermission),
         429 => {
            let wait = Value::parse(&response.body)
               .and_then(|reply| reply.get("retry_after")?.number())
               .unwrap_or(2.0)
               .clamp(0.5, 30.0);
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped above")]
            sleep((wait * 1000.0) as u32).await;
         },
         _ => {
            let code = Value::parse(&response.body).and_then(|reply| reply.get("code")?.unsigned());
            return Err(match code {
               Some(30045) => Failure::NoSlots,
               Some(50045 | 50138 | 40005) => Failure::TooBig,
               Some(50013) => Failure::NoPermission,
               _ => Failure::Refused,
            });
         },
      }
   }
   Err(Failure::Refused)
}

fn row(label: impl Into<String>) -> Choice {
   Choice {
      label:  label.into(),
      icon:   None,
      danger: false,
   }
}

fn plural(count: usize) -> String {
   if count == 1 {
      "1 sound".to_owned()
   } else {
      format!("{count} sounds")
   }
}

async fn copy_from(source: u64) {
   let sounds = match sounds_of(source).await {
      Ok(sounds) => sounds,
      Err(reason) => {
         toast(reason);
         return;
      },
   };
   if sounds.is_empty() {
      toast("This server has no soundboard sounds");
      return;
   }
   let mut rows = vec![row(format!("All sounds ({})", sounds.len()))];
   rows.extend(sounds.iter().map(|sound| row(sound.name.clone())));
   let Some(picked) = choose(Some("Copy which sound?".to_owned()), None, rows).await else {
      toast("Nothing copied");
      return;
   };
   let chosen = match usize::try_from(picked).unwrap_or(usize::MAX) {
      0 => sounds,
      index => match sounds.get(index - 1) {
         Some(sound) => vec![sound.clone()],
         None => {
            toast("Nothing copied");
            return;
         },
      },
   };
   let servers = target_servers(source).await;
   if servers.is_empty() {
      toast("You can't add sounds to any of your other servers");
      return;
   }
   let server_rows = servers.iter().map(|server| row(server.name.clone())).collect::<Vec<_>>();
   let Some(target) = choose(
      Some("Copy to which server?".to_owned()),
      Some("Only servers where you can add sounds are listed.".to_owned()),
      server_rows,
   )
   .await
   .and_then(|index| servers.get(usize::try_from(index).ok()?))
   else {
      toast("Nothing copied");
      return;
   };
   toast(&format!("Copying {} to {}", plural(chosen.len()), target.name));
   let mut copied = 0;
   let mut last_failure = None;
   for (at, sound) in chosen.iter().enumerate() {
      if at > 0 {
         sleep(PAUSE_MS).await;
      }
      match upload(target.id, sound).await {
         Ok(()) => copied += 1,
         Err(failure) => {
            write(Level::Info, &format!("soundboard-cloner: {} was not copied", sound.name));
            let stop = matches!(failure, Failure::NoPermission | Failure::NoSlots);
            last_failure = Some(failure);
            if stop {
               break;
            }
         },
      }
   }
   match last_failure {
      None => toast(&format!("Copied {} to {}", plural(copied), target.name)),
      Some(failure) if copied == 0 => toast(&format!("No sounds copied. {}", failure.sentence())),
      Some(failure) => toast(&format!(
         "Copied {} of {} to {}. {}",
         copied,
         plural(chosen.len()),
         target.name,
         failure.sentence()
      )),
   }
}

struct SoundboardCloner;

#[velacord_sdk::plugin(
   grants: [gateway, discord_write, http],
   description: "Copies soundboard sounds from one server into another server you manage",
   warning: "Downloads the sound you copy from Discord and uploads it to the server you pick. No other service is contacted",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for SoundboardCloner {
   async fn init() -> Result<(), String> {
      let action = add_menu_action(0, MenuTarget::Guild, &MenuAction {
         row:         Choice {
            label:  "Copy soundboard sounds".to_owned(),
            icon:   Some(Icon::Mana("Copy".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      })
      .map_err(|_| "Couldn't add the Copy soundboard sounds row")?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, target: MenuTarget, id: u64) {
      if !matches!(target, MenuTarget::Guild) {
         return;
      }
      if BUSY.replace(true) {
         toast("Still copying the last sounds, please wait");
         return;
      }
      copy_from(id).await;
      BUSY.set(false);
   }
}
