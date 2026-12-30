use std::path::Path;

use phoenix_runtime::store::{
   self,
   Cell,
};
use serde::{
   Deserialize,
   de::DeserializeOwned,
};

use crate::{
   context_menu,
   rows,
};

pub struct Origin {
   pub channel: u64,
   pub author:  u64,
   #[cfg(x86_desktop)]
   pub guild:   Option<u64>,
}

pub struct Shown {
   pub channel: u64,
   pub author:  u64,
   pub own:     bool,
}

#[derive(Deserialize)]
struct Person {
   id: String,
}

fn read<T: DeserializeOwned>(json: &str) -> Option<T> {
   serde_json::from_str(json).ok()
}

pub fn origin_in(json: &str) -> Option<Origin> {
   #[derive(Deserialize)]
   struct Message {
      channel_id: String,
      #[cfg(x86_desktop)]
      guild_id:   Option<String>,
      author:     Person,
   }

   let message = read::<Message>(json)?;
   Some(Origin {
      channel:                   message.channel_id.parse().ok()?,
      author:                    message.author.id.parse().ok()?,
      #[cfg(x86_desktop)]
      guild:                     message.guild_id.and_then(|guild| guild.parse().ok()),
   })
}

pub fn on_screen(message: u64) -> Option<Origin> {
   let drawn = || rows::json(message).map(|json| json.to_string());
   origin_in(&context_menu::message_of_menu(message).or_else(drawn)?)
}

fn saved(database: &Path, message: u64) -> Option<String> {
   let key = format!("%:{message:020}");
   let found = store::query(
      database,
      "SELECT v FROM messages WHERE k LIKE ? LIMIT 1",
      &[key],
   );
   let found = found.ok()?;
   found.first("v").and_then(Cell::text).map(str::to_owned)
}

fn me(database: &Path) -> Option<u64> {
   let me = store::meta(database, "me").ok().flatten()?;
   read::<Person>(&me)?.id.parse().ok()
}

pub fn author(message: u64) -> Option<u64> {
   #[derive(Deserialize)]
   struct Message {
      author: Person,
   }

   let files = phoenix_runtime::state()?.folder_for_files();
   let json = saved(&store::database(&files).ok()?, message)?;
   read::<Message>(&json)?.author.id.parse().ok()
}

pub fn shown(message: u64) -> Option<Shown> {
   let files = phoenix_runtime::state().map(|state| state.folder_for_files());
   let database = files.and_then(|files| store::database(&files).ok());
   let database = database.as_deref();
   let from_disk = || origin_in(&saved(database?, message)?);
   let Origin {
      channel, author, ..
   } = on_screen(message).or_else(from_disk)?;
   let own = database.and_then(me) == Some(author);
   Some(Shown {
      channel,
      author,
      own,
   })
}
