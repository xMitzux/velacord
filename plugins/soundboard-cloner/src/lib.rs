use std::collections::HashMap;

use velacord_sdk::{
   Hold,
   ToJson,
   Tree,
   app,
   coding,
   menus,
   menus::{
      Choice,
      On,
      Row,
   },
   past,
   rest,
   rest::Method,
   screen,
   web,
};

const ADMINISTRATOR: u64 = 1 << 3;
const MANAGE_EXPRESSIONS: u64 = 1 << 30;
const CREATE_EXPRESSIONS: u64 = 1 << 43;
const MOST_SOUND_BYTES: usize = 512 * 1024;
const PAUSE_MS: u32 = 1200;
velacord_sdk::memory! {
   BUSY: bool;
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

async fn sounds_of(guild: u64) -> Result<Vec<Sound>, &'static str> {
   let response = rest::get(format!("/guilds/{guild}/soundboard-sounds"))
      .await
      .map_err(|_| "Couldn't reach Discord to load the sounds")?;
   if !(200..300).contains(&response.status) {
      return Err("The sounds of this server didn't load");
   }
   let body = response
      .body
      .tree()
      .ok_or("Couldn't read this server's sounds")?;
   let list = body.at("items").unwrap_or(body);
   Ok(list
      .items()
      .into_iter()
      .filter_map(|item| {
         Some(Sound {
            id:         item.id("sound_id")?,
            name:       item.text("name")?,
            volume:     item.number("volume").unwrap_or(1.0),
            emoji_id:   item.id("emoji_id"),
            emoji_name: item.text("emoji_name").filter(|name| !name.is_empty()),
         })
      })
      .collect())
}

fn permissions(roles: &Tree, member_roles: &[u64], guild: u64) -> u64 {
   let mut perms = 0;
   for role in roles.items() {
      let Some(id) = role.id("id") else {
         continue;
      };
      if id == guild || member_roles.contains(&id) {
         perms |= role.id("permissions").unwrap_or(0);
      }
   }
   perms
}

async fn my_roles(me: u64) -> HashMap<u64, Vec<u64>> {
   let Ok(rows) = past::ask(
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
         let key = row.any_text(0)?;
         let guild = key
            .split(':')
            .next()?
            .trim_start_matches('0')
            .parse()
            .ok()?;
         let roles = row
            .tree(1)
            .map(|list| {
               list
                  .items()
                  .iter()
                  .filter_map(|role| role.as_id().or_else(|| role.as_text()?.parse().ok()))
                  .collect()
            })
            .unwrap_or_default();
         Some((guild, roles))
      })
      .collect()
}

async fn target_servers(source: u64) -> Vec<Server> {
   let Some(me) = app::me() else {
      return Vec::new();
   };
   let Ok(rows) = past::ask(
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
         let id: u64 = row.any_text(0)?.trim_start_matches('0').parse().ok()?;
         if id == source {
            return None;
         }
         let name = row
            .any_text(1)
            .or_else(|| row.any_text(2))
            .filter(|name| !name.is_empty())?;
         let owner = row
            .any_text(3)
            .or_else(|| row.any_text(4))
            .and_then(|owner| owner.parse::<u64>().ok());
         let allowed = owner == Some(me) || {
            let roles = row.tree(5);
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
   let response = web::fetch(web::Request {
      method:  web::Method::Get,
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
      .map(|(_, value)| {
         value
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned()
      })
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
      sound.name.to_json(),
      coding::base64(&bytes),
      sound.volume.clamp(0.0, 1.0)
   );
   if let Some(emoji) = sound.emoji_id {
      body.push_str(&format!(",\"emoji_id\":\"{emoji}\""));
   } else if let Some(name) = sound.emoji_name.as_deref() {
      body.push_str(&format!(",\"emoji_name\":{}", name.to_json()));
   }
   body.push('}');
   for _ in 0..2 {
      let response = rest::send(
         Method::Post,
         format!("/guilds/{target}/soundboard-sounds"),
         Some(body.clone()),
      )
      .await
      .map_err(|_| Failure::Network)?;
      match response.status {
         200..=299 => return Ok(()),
         401 | 403 => return Err(Failure::NoPermission),
         429 => {
            let wait = response
               .body
               .tree()
               .and_then(|reply| reply.number("retry_after"))
               .unwrap_or(2.0)
               .clamp(0.5, 30.0);
            #[expect(
               clippy::cast_possible_truncation,
               clippy::cast_sign_loss,
               reason = "clamped above"
            )]
            app::sleep((wait * 1000.0) as u32).await;
         },
         _ => {
            let code = response.body.tree().and_then(|reply| reply.id("code"));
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
   Choice::new(label.into())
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
         screen::toast(reason);
         return;
      },
   };
   if sounds.is_empty() {
      screen::toast("This server has no soundboard sounds");
      return;
   }
   let mut rows = vec![row(format!("All sounds ({})", sounds.len()))];
   rows.extend(sounds.iter().map(|sound| row(sound.name.clone())));
   let Some(picked) = screen::ask(Some("Copy which sound?".to_owned()), None, rows).await else {
      screen::toast("Nothing copied");
      return;
   };
   let chosen = match usize::try_from(picked).unwrap_or(usize::MAX) {
      0 => sounds,
      index => {
         match sounds.get(index - 1) {
            Some(sound) => vec![sound.clone()],
            None => {
               screen::toast("Nothing copied");
               return;
            },
         }
      },
   };
   let servers = target_servers(source).await;
   if servers.is_empty() {
      screen::toast("You can't add sounds to any of your other servers");
      return;
   }
   let server_rows = servers
      .iter()
      .map(|server| row(server.name.clone()))
      .collect::<Vec<_>>();
   let Some(target) = screen::ask(
      Some("Copy to which server?".to_owned()),
      Some("Only servers where you can add sounds are listed.".to_owned()),
      server_rows,
   )
   .await
   .and_then(|index| servers.get(usize::try_from(index).ok()?)) else {
      screen::toast("Nothing copied");
      return;
   };
   screen::toast(&format!(
      "Copying {} to {}",
      plural(chosen.len()),
      target.name
   ));
   let mut copied = 0;
   let mut last_failure = None;
   for (at, sound) in chosen.iter().enumerate() {
      if at > 0 {
         app::sleep(PAUSE_MS).await;
      }
      match upload(target.id, sound).await {
         Ok(()) => copied += 1,
         Err(failure) => {
            app::note(&format!("soundboard-cloner: {} was not copied", sound.name));
            let stop = matches!(failure, Failure::NoPermission | Failure::NoSlots);
            last_failure = Some(failure);
            if stop {
               break;
            }
         },
      }
   }
   match last_failure {
      None => screen::toast(&format!("Copied {} to {}", plural(copied), target.name)),
      Some(failure) if copied == 0 => {
         screen::toast(&format!("No sounds copied. {}", failure.sentence()))
      },
      Some(failure) => {
         screen::toast(&format!(
            "Copied {} of {} to {}. {}",
            copied,
            plural(chosen.len()),
            target.name,
            failure.sentence()
         ))
      },
   }
}

struct SoundboardCloner;

#[velacord_sdk::plugin(
   description: "Copies soundboard sounds from one server into another server you manage",
   warning: "Downloads the sound you copy from Discord and uploads it to the server you pick. No other service is contacted",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for SoundboardCloner {
   async fn start() -> Result<(), String> {
      menus::add(0u32, On::Guild, &Row::new("Copy soundboard sounds", "Copy"))
         .needed("Couldn't add the Copy soundboard sounds row")?;
      Ok(())
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, target: On, id: u64) {
      if !matches!(target, On::Guild) {
         return;
      }
      if BUSY.replace(true) {
         screen::toast("Still copying the last sounds, please wait");
         return;
      }
      copy_from(id).await;
      BUSY.set(false);
   }
}
