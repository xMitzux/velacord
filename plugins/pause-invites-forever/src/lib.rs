use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Icon,
   Tree,
   app,
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   past::{
      self,
      Cell,
   },
   rest::{
      self,
      Method,
   },
   screen,
};

const ADMINISTRATOR: u64 = 1 << 3;
const MANAGE_GUILD: u64 = 1 << 5;
const PAUSED: &str = "INVITES_DISABLED";

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static ALLOWED: RefCell<HashMap<u64, bool>> = RefCell::new(HashMap::new());
   static LEARNING: RefCell<bool> = const { RefCell::new(false) };
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
}

fn id_of(value: &Tree) -> Option<u64> {
   value.as_id().or_else(|| value.as_text()?.parse().ok())
}

fn bits(value: Option<Tree>) -> u64 {
   value
      .and_then(|value| {
         value
            .as_text()
            .and_then(|text| text.parse().ok())
            .or_else(|| value.as_id())
      })
      .unwrap_or(0)
}

async fn can_manage(guild: &Tree, guild_id: u64, me: u64) -> bool {
   let owner = guild
      .at("properties")
      .and_then(|properties| properties.at("owner_id"))
      .or_else(|| guild.at("owner_id"))
      .as_ref()
      .and_then(id_of);
   if owner == Some(me) {
      return true;
   }
   let member = past::ask(
      "SELECT CAST(v AS TEXT) FROM members WHERE k = ? LIMIT 1".to_owned(),
      vec![format!("{guild_id:020}:{me:020}")],
   )
   .await
   .ok()
   .and_then(|rows| text_of(rows.rows.first()?.first()))
   .and_then(|text| Tree::parse(&text));
   let held = member
      .and_then(|member| member.at("roles"))
      .map(|roles| roles.items().iter().filter_map(id_of).collect::<Vec<_>>())
      .unwrap_or_default();
   let perms = guild
      .list("roles")
      .iter()
      .filter(|role| {
         role
            .at("id")
            .as_ref()
            .and_then(id_of)
            .is_some_and(|id| id == guild_id || held.contains(&id))
      })
      .fold(0, |perms, role| perms | bits(role.at("permissions")));
   perms & (ADMINISTRATOR | MANAGE_GUILD) != 0
}

async fn learn_permissions() -> Result<(), String> {
   let Some(me) = app::me() else {
      LEARNING.set(false);
      return Ok(());
   };
   let rows = past::ask(
      "SELECT k, CAST(v AS TEXT) FROM guilds".to_owned(),
      Vec::new(),
   )
   .await?;
   let mut allowed = HashMap::new();
   for row in &rows.rows {
      let Some(id) = text_of(row.first()).and_then(|key| key.parse::<u64>().ok()) else {
         continue;
      };
      let Some(guild) = text_of(row.get(1)).and_then(|text| Tree::parse(&text)) else {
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
   let response = rest::get(format!("/guilds/{guild}")).await.map_err(|err| {
      app::note(&format!("pause-invites-forever: {err:?}"));
      "Couldn't reach Discord. Please try again."
   })?;
   if response.status != 200 {
      return Err("Couldn't load this server. Please try again.");
   }
   let found = response.body.tree().ok_or("Couldn't read this server")?;
   Ok(found
      .list("features")
      .iter()
      .filter_map(Tree::as_text)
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
         screen::toast(problem);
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
   let picked = screen::ask(Some(title.to_owned()), Some(message.to_owned()), vec![
      option(confirm, !paused),
      option("Cancel", false),
   ])
   .await;
   if picked != Some(0) {
      screen::toast("Nothing was changed");
      return;
   }
   if paused {
      list.retain(|feature| feature != PAUSED);
   } else {
      list.push(PAUSED.to_owned());
   }
   match rest::send(
      Method::Patch,
      format!("/guilds/{guild}"),
      Some(format!(r#"{{"features":{}}}"#, quoted_list(&list))),
   )
   .await
   {
      Ok(response) if (200..300).contains(&response.status) => {
         screen::toast(if paused {
            "Invites are back on"
         } else {
            "Invites are paused until you turn them back on"
         });
      },
      Ok(response) if response.status == 403 => {
         screen::toast("You need the Manage Server permission for this")
      },
      Ok(response) => {
         app::warn(&format!("pause-invites-forever: HTTP {}", response.status));
         screen::toast("Couldn't change invites. Please try again.");
      },
      Err(err) => {
         app::warn(&format!("pause-invites-forever: {err:?}"));
         screen::toast("Couldn't reach Discord. Please try again.");
      },
   }
}

struct PauseInvitesForever;

#[velacord_sdk::plugin(
   description: "Adds a row to the server menu that pauses all invites until you turn them back on, or turns them back on. Needs the Manage Server permission",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for PauseInvitesForever {
   async fn start() -> Result<(), String> {
      let action = menus::add(0u32, On::Guild, &Row {
         face:       Choice {
            label:  "Pause or resume invites".to_owned(),
            icon:   Some(Icon::Named("PaperLock".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      if let Err(err) = learn_permissions().await {
         app::note(&format!("pause-invites-forever: {err}"));
      }
      Ok(())
   }

   fn row_fits(_tag: u32, _target: On, id: u64) -> bool {
      if !LEARNING.replace(true) {
         app::later(0u32, 0);
      }
      ALLOWED.with_borrow(|allowed| allowed.get(&id).copied().unwrap_or(true))
   }

   async fn later(_tag: u32, _id: u64) {
      if let Err(err) = learn_permissions().await {
         app::note(&format!("pause-invites-forever: {err}"));
      }
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      toggle(id).await;
   }
}
