mod kit;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   discord::get,
   json::{
      Kind as JsonKind,
      Value,
   },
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
      ButtonStyle,
      Choice,
      Component,
      Dialog,
      DialogSize,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Scroll,
      Space,
      TextStyle,
      add_menu_action,
      open_dialog,
      toast,
   },
};

const MENU: u32 = 1;
const ROOT: u32 = 10;
const CLOSE: u32 = 11;
const ADMINISTRATOR: u64 = 1 << 3;
const VIOLET: u32 = 0x7C_5CF6;
const RED: u32 = 0xED_4245;
const ORANGE: u32 = 0xF0_B232;
const BLUE: u32 = 0x5B_8DEF;
const GREY: u32 = 0x80_848E;

const DANGEROUS: [(u64, &str); 7] = [
   (1 << 3, "Administrator"),
   (1 << 5, "Manage Server"),
   (1 << 28, "Manage Roles"),
   (1 << 2, "Ban Members"),
   (1 << 1, "Kick Members"),
   (1 << 29, "Manage Webhooks"),
   (1 << 17, "Mention Everyone"),
];

#[derive(Clone)]
struct Role {
   id:          u64,
   name:        String,
   permissions: u64,
   bot:         Option<u64>,
}

struct App {
   name:     String,
   bot:      Option<(u64, String)>,
   added_by: Option<(u64, String)>,
   scopes:   Vec<String>,
   kind:     String,
   role:     Option<Role>,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Mounted>> = const { RefCell::new(None) };
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

fn word(value: &Value, key: &str) -> Option<String> {
   value
      .get(key)
      .and_then(|found| found.text())
      .filter(|text| !text.trim().is_empty())
}

async fn guild_row(guild: u64) -> Vec<Cell> {
   sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name'), \
       json_extract(CAST(v AS TEXT), '$.roles') FROM guilds WHERE k = ? LIMIT 1"
         .to_owned(),
      vec![format!("{guild:020}")],
   )
   .await
   .inspect_err(|err| write(Level::Info, &format!("bot-audit: reading the server: {err}")))
   .ok()
   .and_then(|rows| rows.rows.into_iter().next())
   .unwrap_or_default()
}

fn read_roles(text: Option<String>) -> Vec<Role> {
   let Some(value) = text.and_then(|text| Value::parse(&text)) else {
      return Vec::new();
   };
   let items = match value.kind() {
      JsonKind::Array => value.items(),
      JsonKind::Object => value.entries().into_iter().map(|(_, role)| role).collect(),
      _ => Vec::new(),
   };
   items
      .iter()
      .filter_map(|role| {
         let tags = role.get("tags");
         Some(Role {
            id:          role.get("id")?.unsigned()?,
            name:        word(role, "name").unwrap_or_else(|| "Unnamed role".to_owned()),
            permissions: role.get("permissions").and_then(|bits| bits.unsigned()).unwrap_or(0),
            bot:         tags.and_then(|tags| {
               tags
                  .get("bot_id")
                  .or_else(|| tags.get("botId"))
                  .and_then(|id| id.unsigned())
            }),
         })
      })
      .collect()
}

fn person(user: &Value) -> Option<(u64, String)> {
   let id = user.get("id").and_then(|id| id.unsigned())?;
   let name = word(user, "global_name")
      .or_else(|| word(user, "username"))
      .unwrap_or_else(|| format!("User {id}"));
   Some((id, name))
}

fn kind_label(kind: &str) -> String {
   match kind {
      "discord" => "Discord app".to_owned(),
      "twitch" => "Twitch".to_owned(),
      "youtube" => "YouTube".to_owned(),
      "guild_subscription" => "Server subscriptions".to_owned(),
      other => other.to_owned(),
   }
}

fn read_app(item: &Value, roles: &[Role]) -> App {
   let application = item.get("application");
   let bot = application
      .as_ref()
      .and_then(|application| application.get("bot"))
      .and_then(|bot| {
         let id = bot.get("id").and_then(|id| id.unsigned())?;
         Some((id, word(&bot, "username").unwrap_or_else(|| format!("Bot {id}"))))
      });
   let name = application
      .as_ref()
      .and_then(|application| word(application, "name"))
      .or_else(|| word(item, "name"))
      .unwrap_or_else(|| "Unnamed app".to_owned());
   let role_id = item.get("role_id").and_then(|id| id.unsigned());
   let role = roles
      .iter()
      .find(|role| {
         bot.as_ref().is_some_and(|(id, _)| role.bot == Some(*id)) || role_id == Some(role.id)
      })
      .cloned();
   App {
      name,
      bot,
      added_by: item.get("user").and_then(|user| person(&user)),
      scopes: item
         .get("scopes")
         .map(|list| list.items().iter().filter_map(Value::text).collect())
         .unwrap_or_default(),
      kind: kind_label(&word(item, "type").unwrap_or_default()),
      role,
   }
}

fn app_from_role(role: &Role) -> App {
   App {
      name:     role.name.clone(),
      bot:      role.bot.map(|id| (id, format!("Bot {id}"))),
      added_by: None,
      scopes:   Vec::new(),
      kind:     "Bot role".to_owned(),
      role:     Some(role.clone()),
   }
}

fn dangers(role: Option<&Role>) -> Vec<&'static str> {
   let bits = role.map_or(0, |role| role.permissions);
   DANGEROUS
      .iter()
      .filter(|(bit, _)| bits & bit != 0)
      .map(|(_, name)| *name)
      .collect()
}

fn is_admin(app: &App) -> bool {
   app.role.as_ref().is_some_and(|role| role.permissions & ADMINISTRATOR != 0)
}

fn app_card(app: &App, full: bool) -> Option<Node> {
   let risky = dangers(app.role.as_ref());
   let accent = if is_admin(app) {
      RED
   } else if risky.is_empty() {
      BLUE
   } else {
      ORANGE
   };
   let card = kit::card(Some(&app.name), Some(accent))?;
   let bot = app
      .bot
      .as_ref()
      .map_or_else(|| "No bot account".to_owned(), |(_, name)| format!("Bot account: {name}"));
   kit::add(&card, kit::text(&format!("{bot} \u{b7} {}", app.kind), TextStyle::Body));
   if full {
      let added = app
         .added_by
         .as_ref()
         .map_or_else(|| "Added by an unknown person".to_owned(), |(_, name)| format!("Added by {name}"));
      kit::add(&card, kit::text(&added, TextStyle::Body));
   }
   if !app.scopes.is_empty() {
      kit::add(
         &card,
         kit::text(&format!("Can use: {}", app.scopes.join(", ")), TextStyle::Muted),
      );
   }
   match &app.role {
      Some(role) => {
         kit::add(&card, kit::text(&format!("Its role: {}", role.name), TextStyle::Muted));
      },
      None => kit::add(&card, kit::text("No role of its own", TextStyle::Muted)),
   }
   if !risky.is_empty() {
      let badges = kit::row(0, Space::Xs)?;
      for name in risky {
         kit::add(&badges, kit::badge(name, if name == "Administrator" { RED } else { ORANGE }));
      }
      card.insert(&badges, None);
   } else if app.role.is_some() {
      let badges = kit::row(0, Space::Xs)?;
      kit::add(&badges, kit::badge("No risky permissions", GREY));
      card.insert(&badges, None);
   }
   Some(card)
}

fn build(apps: &[App], full: bool) -> Option<(Node, Node)> {
   let root = kit::column(ROOT, Space::Md)?;
   if !full {
      kit::add(
         &root,
         kit::text(
            "Only bot roles are shown, because you can't see the server's app list.",
            TextStyle::Muted,
         ),
      );
   }
   let tiles = kit::row(0, Space::Sm)?;
   let admins = apps.iter().filter(|app| is_admin(app)).count();
   kit::add(&tiles, kit::stat("Apps", &apps.len().to_string(), Some("bots and integrations"), Some(VIOLET)));
   kit::add(
      &tiles,
      kit::stat(
         "With admin rights",
         &admins.to_string(),
         Some("can do anything in the server"),
         Some(if admins > 0 { RED } else { BLUE }),
      ),
   );
   if full {
      let mut adders: HashMap<u64, (String, usize)> = HashMap::new();
      for (id, name) in apps.iter().filter_map(|app| app.added_by.as_ref()) {
         adders.entry(*id).or_insert_with(|| (name.clone(), 0)).1 += 1;
      }
      let top = adders.values().max_by_key(|(_, count)| *count).map(|(name, count)| {
         if *count == 1 {
            format!("{name} added 1")
         } else {
            format!("{name} added {count}")
         }
      });
      let people = adders.len();
      kit::add(
         &tiles,
         kit::stat(
            "Added by",
            &if people == 1 { "1 person".to_owned() } else { format!("{people} people") },
            top.as_deref(),
            Some(BLUE),
         ),
      );
   }
   root.insert(&tiles, None);
   let scroll = Node::create(
      0,
      &Component::Scroll(Scroll {
         max_height: Some(460),
         columns:    1,
      }),
   )
   .ok()?;
   let list = kit::column(0, Space::Sm)?;
   if apps.is_empty() {
      kit::add(&list, kit::text("No bots or apps found.", TextStyle::Muted));
   }
   for app in apps {
      kit::add(&list, app_card(app, full));
   }
   scroll.insert(&list, None);
   root.insert(&scroll, None);
   let footer = kit::row(0, Space::Sm)?;
   kit::add(&footer, kit::button(CLOSE, "Close", ButtonStyle::Primary));
   Some((root, footer))
}

enum Fetched {
   Apps(Vec<Value>),
   Refused,
   Failed,
}

async fn fetch(guild: u64) -> Fetched {
   match get(format!("/guilds/{guild}/integrations")).await {
      Ok(response) if response.status == 200 => {
         Value::parse(&response.body).map_or(Fetched::Failed, |list| Fetched::Apps(list.items()))
      },
      Ok(response) if response.status == 403 => Fetched::Refused,
      Ok(response) => {
         write(Level::Warn, &format!("bot-audit: HTTP {}", response.status));
         Fetched::Failed
      },
      Err(err) => {
         write(Level::Warn, &format!("bot-audit: {}", err.name()));
         Fetched::Failed
      },
   }
}

fn rank(apps: &mut [App]) {
   apps.sort_by(|left, right| {
      is_admin(right)
         .cmp(&is_admin(left))
         .then_with(|| dangers(right.role.as_ref()).len().cmp(&dangers(left.role.as_ref()).len()))
         .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
   });
}

async fn open(guild: u64) {
   toast("Loading bots and apps");
   let row = guild_row(guild).await;
   let server = cell_text(row.first())
      .or_else(|| cell_text(row.get(1)))
      .unwrap_or_else(|| "this server".to_owned());
   let roles = read_roles(cell_text(row.get(2)));
   let fetched = fetch(guild).await;
   let full = matches!(fetched, Fetched::Apps(_));
   let refused = matches!(fetched, Fetched::Refused);
   let mut apps = match fetched {
      Fetched::Apps(items) => {
         let mut apps = items.iter().map(|item| read_app(item, &roles)).collect::<Vec<_>>();
         let covered = apps
            .iter()
            .filter_map(|app| app.role.as_ref().map(|role| role.id))
            .collect::<HashSet<_>>();
         apps.extend(
            roles
               .iter()
               .filter(|role| role.bot.is_some() && !covered.contains(&role.id))
               .map(app_from_role),
         );
         apps
      },
      Fetched::Refused | Fetched::Failed => {
         roles.iter().filter(|role| role.bot.is_some()).map(app_from_role).collect()
      },
   };
   match (full, refused, apps.is_empty()) {
      (true, ..) => {},
      (false, true, false) => {
         toast("You need the Manage Server permission to see who added apps. Showing bot roles only");
      },
      (false, true, true) => {
         toast("You need the Manage Server permission to see this server's apps");
         return;
      },
      (false, false, false) => toast("Couldn't load the app list. Showing bot roles only"),
      (false, false, true) => {
         toast("Couldn't load the app list. Try again in a moment");
         return;
      },
   }
   rank(&mut apps);
   let Some((root, footer)) = build(&apps, full) else {
      toast("Couldn't open the app list");
      return;
   };
   let subtitle = match apps.len() {
      1 => format!("{server} \u{b7} 1 app, riskiest first"),
      count => format!("{server} \u{b7} {count} apps, riskiest first"),
   };
   SHOWN.set(None);
   match open_dialog(
      &Dialog {
         title:    "Bots and apps".to_owned(),
         subtitle: Some(subtitle),
         size:     DialogSize::Large,
      },
      &root,
      Some(&footer),
   ) {
      Ok(mounted) => SHOWN.set(Some(mounted)),
      Err(err) => {
         write(Level::Warn, &format!("bot-audit: dialog: {}", err.name()));
         toast("Couldn't open the app list");
      },
   }
}

struct BotAudit;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read],
   description: "Adds a Bots and apps row to the server menu that shows every bot, who added it and which risky permissions it has",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for BotAudit {
   async fn init() -> Result<(), String> {
      let action = add_menu_action(MENU, MenuTarget::Guild, &MenuAction {
         row:         Choice {
            label:  "Bots and apps".to_owned(),
            icon:   Some(Icon::Mana("Robot".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      open(id).await;
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if matches!((tag, &event), (CLOSE, Event::Press) | (_, Event::Dismissed)) {
         SHOWN.set(None);
      }
   }
}
