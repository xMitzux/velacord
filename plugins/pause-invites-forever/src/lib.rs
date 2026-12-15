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
      defer,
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
const MANAGE_GUILD: u64 = 1 << 5;
const PAUSED: &str = "INVITES_DISABLED";

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static ALLOWED: RefCell<HashMap<u64, bool>> = RefCell::new(HashMap::new());
   static LEARNING: RefCell<bool> = const { RefCell::new(false) };
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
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

async fn can_manage(guild: &Value, guild_id: u64, me: u64) -> bool {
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
   .and_then(|rows| text_of(rows.rows.first()?.first()))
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
      .filter(|role| role.get("id").as_ref().and_then(id_of).is_some_and(|id| id == guild_id || held.contains(&id)))
      .fold(0, |perms, role| perms | bits(role.get("permissions")));
   perms & (ADMINISTRATOR | MANAGE_GUILD) != 0
}

async fn learn_permissions() -> Result<(), String> {
   let Some(me) = current_user() else {
      LEARNING.set(false);
      return Ok(());
   };
   let rows = sql("SELECT k, CAST(v AS TEXT) FROM guilds".to_owned(), Vec::new()).await?;
   let mut allowed = HashMap::new();
   for row in &rows.rows {
      let Some(id) = text_of(row.first()).and_then(|key| key.parse::<u64>().ok()) else {
         continue;
      };
      let Some(guild) = text_of(row.get(1)).and_then(|text| Value::parse(&text)) else {
         continue;
      };
      allowed.insert(id, can_manage(&guild, id, me).await);
   }
   ALLOWED.set(allowed);
   LEARNING.set(true);
   Ok(())
}

fn quoted_list(items: &[String]) -> String {
   let quoted = items
      .iter()
      .map(|item| format!("\"{}\"", item.replace('\\', "\\\\").replace('"', "\\\"")))
      .collect::<Vec<_>>();
   format!("[{}]", quoted.join(","))
}

async fn features(guild: u64) -> Result<Vec<String>, &'static str> {
   let response = get(format!("/guilds/{guild}")).await.map_err(|err| {
      write(Level::Info, &format!("pause-invites-forever: {err:?}"));
      "Couldn't reach Discord. Please try again."
   })?;
   if response.status != 200 {
      return Err("Couldn't load this server. Please try again.");
   }
   let found = Value::parse(&response.body).ok_or("Couldn't read this server")?;
   Ok(found
      .get("features")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .filter_map(Value::text)
      .collect())
}

fn option(label: &str, danger: bool) -> Choice {
   Choice {
      label: label.to_owned(),
      icon: None,
      danger,
   }
}

async fn toggle(guild: u64) {
   let mut list = match features(guild).await {
      Ok(list) => list,
      Err(problem) => {
         toast(problem);
         return;
      },
   };
   let paused = list.iter().any(|feature| feature == PAUSED);
   let (title, message, confirm) = if paused {
      (
         "Turn invites back on?",
         "People can join this server with invites again.",
         "Turn invites on",
      )
   } else {
      (
         "Pause invites with no end date?",
         "Nobody can join this server with an invite until you turn invites back on here.",
         "Pause invites",
      )
   };
   let picked = choose(Some(title.to_owned()), Some(message.to_owned()), vec![
      option(confirm, !paused),
      option("Cancel", false),
   ])
   .await;
   if picked != Some(0) {
      toast("Nothing was changed");
      return;
   }
   if paused {
      list.retain(|feature| feature != PAUSED);
   } else {
      list.push(PAUSED.to_owned());
   }
   let request = Write {
      method: WriteMethod::Patch,
      path:   format!("/guilds/{guild}"),
      body:   Some(format!(r#"{{"features":{}}}"#, quoted_list(&list))),
   };
   match send(request).await {
      Ok(response) if (200..300).contains(&response.status) => {
         toast(if paused { "Invites are back on" } else { "Invites are paused until you turn them back on" });
      },
      Ok(response) if response.status == 403 => toast("You need the Manage Server permission for this"),
      Ok(response) => {
         write(Level::Warn, &format!("pause-invites-forever: HTTP {}", response.status));
         toast("Couldn't change invites. Please try again.");
      },
      Err(err) => {
         write(Level::Warn, &format!("pause-invites-forever: {err:?}"));
         toast("Couldn't reach Discord. Please try again.");
      },
   }
}

struct PauseInvitesForever;

#[velacord_sdk::plugin(
   grants: [gateway, discord_write],
   description: "Adds a row to the server menu that pauses all invites until you turn them back on, or turns them back on. Needs the Manage Server permission",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for PauseInvitesForever {
   async fn init() -> Result<(), String> {
      let action = add_menu_action(0, MenuTarget::Guild, &MenuAction {
         row:         Choice {
            label:  "Pause or resume invites".to_owned(),
            icon:   Some(Icon::Mana("PaperLock".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      if let Err(err) = learn_permissions().await {
         write(Level::Info, &format!("pause-invites-forever: {err}"));
      }
      Ok(())
   }

   fn menu_action_visible(_tag: u32, _target: MenuTarget, id: u64) -> bool {
      if !LEARNING.replace(true) {
         defer(0, 0);
      }
      ALLOWED.with_borrow(|allowed| allowed.get(&id).copied().unwrap_or(true))
   }

   async fn deferred(_tag: u32, _id: u64) {
      if let Err(err) = learn_permissions().await {
         write(Level::Info, &format!("pause-invites-forever: {err}"));
      }
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      toggle(id).await;
   }
}
