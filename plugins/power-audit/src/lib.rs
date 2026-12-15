mod kit;
mod page;

use std::cell::RefCell;

use exports::velacord::plugin::{
   commands_handler::Outcome,
   ui_handler::Event,
};
use velacord::plugin::{
   commands::{
      Command,
      register,
   },
   host::current_user,
   json::Value,
   log::{
      Level,
      write,
   },
   settings::{
      Kind,
      Spec,
      define,
   },
   stores::{
      Cell,
      sql,
   },
   types::Place,
   ui::{
      ButtonStyle,
      Space,
      TextStyle,
      copy,
      toast,
   },
};

use crate::page::Page;

const OPEN: &str = "open";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 10;
const COPY_TEXT: u32 = 11;
const REFRESH: u32 = 12;
const RED: u32 = 0xED_4245;
const GOLD: u32 = 0xF6_C453;
const BLUE: u32 = 0x5B_8DEF;
const ADMINISTRATOR: u64 = 1 << 3;

const RIGHTS: &[(u64, &str)] = &[
   (1 << 5, "Manage server"),
   (1 << 28, "Manage roles"),
   (1 << 29, "Manage webhooks"),
   (1 << 4, "Manage channels"),
   (1 << 2, "Ban"),
   (1 << 1, "Kick"),
   (1 << 40, "Time out"),
   (1 << 13, "Delete messages"),
   (1 << 17, "Ping everyone"),
   (1 << 30, "Manage emojis"),
   (1 << 33, "Manage events"),
   (1 << 24, "Move people"),
];

struct Power {
   server: String,
   owner:  bool,
   admin:  bool,
   rights: Vec<&'static str>,
   from:   Vec<String>,
}

impl Power {
   fn weight(&self) -> (bool, bool, usize) {
      (self.owner, self.admin, self.rights.len())
   }
}

thread_local! {
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn number(value: &Value) -> Option<u64> {
   value.unsigned().or_else(|| value.text()?.trim().parse().ok())
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

fn power_in(guild_id: u64, guild: &Value, my_roles: &[u64], me: u64) -> Option<Power> {
   let server = guild
      .get("properties")
      .and_then(|properties| properties.get("name"))
      .or_else(|| guild.get("name"))
      .and_then(|name| name.text())
      .unwrap_or_else(|| "Unknown server".to_owned());
   let owner_id = guild
      .get("properties")
      .and_then(|properties| properties.get("owner_id"))
      .or_else(|| guild.get("owner_id"))
      .and_then(|id| number(&id));
   let owner = owner_id == Some(me);
   let mut perms = 0u64;
   let mut from = Vec::new();
   for role in guild.get("roles").map(|roles| roles.items()).unwrap_or_default() {
      let Some(id) = role.get("id").and_then(|id| number(&id)) else {
         continue;
      };
      if id != guild_id && !my_roles.contains(&id) {
         continue;
      }
      let bits = role.get("permissions").and_then(|bits| number(&bits)).unwrap_or(0);
      perms |= bits;
      let strong = bits & ADMINISTRATOR != 0 || RIGHTS.iter().any(|(bit, _)| bits & bit != 0);
      if strong {
         let name = role.get("name").and_then(|name| name.text()).unwrap_or_default();
         from.push(if id == guild_id { "@everyone".to_owned() } else { format!("@{}", name.trim_start_matches('@')) });
      }
   }
   let admin = perms & ADMINISTRATOR != 0;
   let rights = if admin || owner {
      Vec::new()
   } else {
      RIGHTS.iter().filter(|(bit, _)| perms & bit != 0).map(|(_, name)| *name).collect::<Vec<_>>()
   };
   (owner || admin || !rights.is_empty()).then_some(Power {
      server,
      owner,
      admin,
      rights,
      from,
   })
}

async fn gather() -> Option<(usize, Vec<Power>)> {
   let me = current_user()?;
   let guilds = match sql("SELECT k, CAST(v AS TEXT) FROM guilds".to_owned(), Vec::new()).await {
      Ok(rows) => rows.rows,
      Err(err) => {
         write(Level::Warn, &format!("power-audit: reading servers: {err}"));
         return None;
      },
   };
   let memberships = match sql(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("%:{me:020}")],
   )
   .await
   {
      Ok(rows) => rows
         .rows
         .iter()
         .filter_map(|row| {
            let guild = text_of(row.first())?.split(':').next()?.trim().parse::<u64>().ok()?;
            let roles = Value::parse(&text_of(row.get(1))?)?
               .items()
               .iter()
               .filter_map(number)
               .collect::<Vec<_>>();
            Some((guild, roles))
         })
         .collect::<Vec<_>>(),
      Err(err) => {
         write(Level::Warn, &format!("power-audit: reading memberships: {err}"));
         Vec::new()
      },
   };
   let total = guilds.len();
   let mut powers = Vec::new();
   for row in &guilds {
      let Some(guild_id) = text_of(row.first()).and_then(|key| key.trim().parse::<u64>().ok()) else {
         continue;
      };
      let Some(guild) = text_of(row.get(1)).and_then(|text| Value::parse(&text)) else {
         continue;
      };
      let roles = memberships
         .iter()
         .find(|(guild, _)| *guild == guild_id)
         .map(|(_, roles)| roles.as_slice())
         .unwrap_or(&[]);
      if let Some(power) = power_in(guild_id, &guild, roles, me) {
         powers.push(power);
      }
   }
   powers.sort_by(|a, b| b.weight().cmp(&a.weight()).then_with(|| a.server.to_lowercase().cmp(&b.server.to_lowercase())));
   Some((total, powers))
}

fn summary(total: usize, powers: &[Power]) -> String {
   if powers.is_empty() {
      return format!("You have no special rights in any of your {total} servers. A stolen account couldn't do much harm there.");
   }
   let owned = powers.iter().filter(|power| power.owner).count();
   let admin = powers.iter().filter(|power| power.admin && !power.owner).count();
   let mut parts = Vec::new();
   if owned > 0 {
      parts.push(page::plural(owned as u64, "server you own", "servers you own"));
   }
   if admin > 0 {
      parts.push(page::plural(admin as u64, "server where you are admin", "servers where you are admin"));
   }
   let other = powers.len() - owned - admin;
   if other > 0 {
      parts.push(page::plural(other as u64, "server where you can moderate", "servers where you can moderate"));
   }
   format!(
      "{} of your {total} servers give you strong rights: {}. If someone gets into your account, they get these rights too. Give back roles you no longer need.",
      powers.len(),
      parts.join(", ")
   )
}

fn describe(power: &Power) -> String {
   if power.owner {
      "Owner: you can do everything".to_owned()
   } else if power.admin {
      "Administrator: you can do everything".to_owned()
   } else {
      power.rights.join(", ")
   }
}

fn count_or_dash(count: usize) -> String {
   if count == 0 { "\u{2014}".to_owned() } else { count.to_string() }
}

async fn fill_page() {
   let Some((total, powers)) = gather().await else {
      toast("Couldn't read your servers yet. Try again in a moment");
      return;
   };
   let Some(content) = kit::column(0, Space::Md) else {
      return;
   };
   let owned = powers.iter().filter(|power| power.owner).count();
   let admin = powers.iter().filter(|power| power.admin && !power.owner).count();
   let moderate = powers.len() - owned - admin;
   if let Some(tiles) = kit::row(0, Space::Sm) {
      kit::add(&tiles, kit::stat("Servers", &total.to_string(), Some("you are in"), Some(BLUE)));
      kit::add(&tiles, kit::stat("Owned", &count_or_dash(owned), Some("full control"), Some(GOLD)));
      kit::add(&tiles, kit::stat("Admin", &count_or_dash(admin), Some("can do everything"), Some(RED)));
      kit::add(&tiles, kit::stat("Moderate", &count_or_dash(moderate), Some("some strong rights"), None));
      content.insert(&tiles, None);
   }
   kit::add(&content, kit::text(&summary(total, &powers), TextStyle::Body));
   if !powers.is_empty()
      && let Some(list) = kit::card(Some("Servers with strong rights"), None)
   {
      for (index, power) in powers.iter().enumerate() {
         let Some(line) = kit::column(0, Space::Xs) else {
            continue;
         };
         let Some(title) = kit::row(0, Space::Sm) else {
            continue;
         };
         kit::add(&title, kit::text(&power.server, TextStyle::Label));
         if power.owner {
            kit::add(&title, kit::badge("Owner", GOLD));
         } else if power.admin {
            kit::add(&title, kit::badge("Admin", RED));
         }
         line.insert(&title, None);
         kit::add(&line, kit::text(&describe(power), TextStyle::Muted));
         if !power.owner && !power.from.is_empty() {
            kit::add(&line, kit::text(&format!("From {}", power.from.join(", ")), TextStyle::Muted));
         }
         if index > 0 {
            kit::add(&list, kit::divider());
         }
         list.insert(&line, None);
      }
      content.insert(&list, None);
   }
   if let Some(actions) = kit::row(0, Space::Sm) {
      kit::add(&actions, kit::button(COPY_TEXT, "Copy as text", ButtonStyle::Secondary));
      kit::add(&actions, kit::button(REFRESH, "Refresh", ButtonStyle::Secondary));
      content.insert(&actions, None);
   }
   PAGE.with_borrow_mut(|page| {
      if let Some(page) = page.as_mut() {
         page.fill(content);
      }
   });
}

async fn open_audit() {
   PAGE.set(None);
   match Page::open("Your server rights", PAGE_ROOT) {
      Some(page) => {
         PAGE.set(Some(page));
         fill_page().await;
      },
      None => toast("Couldn't open your server rights"),
   }
}

async fn copy_text() {
   let Some((total, powers)) = gather().await else {
      toast("Couldn't read your servers yet. Try again in a moment");
      return;
   };
   let mut lines = vec![summary(total, &powers), String::new()];
   for power in &powers {
      let mut line = format!("{}: {}", power.server, describe(power));
      if !power.owner && !power.from.is_empty() {
         line.push_str(&format!(" (from {})", power.from.join(", ")));
      }
      lines.push(line);
   }
   copy(&lines.join("\n"));
   toast("Copied your server rights");
}

struct PowerAudit;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Lists the servers where your account has strong rights, like admin or ban, so you know what a stolen account could do",
   version: "1.1.2",
   author: "Velacord",
)]
impl Plugin for PowerAudit {
   async fn init() -> Result<(), String> {
      define(&[Spec {
         key:         OPEN.to_owned(),
         title:       "Open your server rights".to_owned(),
         description: Some("See every server where you own, admin or moderate. You can also type /serverrights".to_owned()),
         kind:        Kind::Button(None),
      }]);
      let command = register(COMMAND, "serverrights", "Lists the servers where your account has strong rights", None)
         .inspect_err(|err| write(Level::Info, &format!("power-audit: no /serverrights: {err:?}")))
         .ok();
      HELD.set(command);
      Ok(())
   }

   async fn setting_pressed(key: String) {
      if key == OPEN {
         open_audit().await;
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open_audit().await;
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (COPY_TEXT, Event::Press) => copy_text().await,
         (REFRESH, Event::Press) => {
            fill_page().await;
            toast("Updated");
         },
         _ => {},
      }
   }
}
