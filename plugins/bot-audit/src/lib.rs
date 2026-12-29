use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   app,
   build,
   data,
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
   rest,
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Part,
      Scroll,
      Touch,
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
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

fn word(value: &Tree, key: &str) -> Option<String> {
   value
      .field(key)
      .and_then(|found| found.as_text())
      .filter(|text| !text.trim().is_empty())
}

async fn guild_row(guild: u64) -> Vec<Cell> {
   past::ask(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name'), \
       json_extract(CAST(v AS TEXT), '$.roles') FROM guilds WHERE k = ? LIMIT 1"
         .to_owned(),
      vec![format!("{guild:020}")],
   )
   .await
   .inspect_err(|err| app::note(&format!("bot-audit: reading the server: {err}")))
   .ok()
   .and_then(|rows| rows.rows.into_iter().next())
   .unwrap_or_default()
}

fn read_roles(text: Option<String>) -> Vec<Role> {
   let Some(value) = text.and_then(|text| Tree::parse(&text)) else {
      return Vec::new();
   };
   let items = match value.sort() {
      data::Kind::List => value.items(),
      data::Kind::Object => value.entries().into_iter().map(|(_, role)| role).collect(),
      _ => Vec::new(),
   };
   items
      .iter()
      .filter_map(|role| {
         let tags = role.at("tags");
         Some(Role {
            id:          role.id("id")?,
            name:        word(role, "name").unwrap_or_else(|| "Unnamed role".to_owned()),
            permissions: role.id("permissions").unwrap_or(0),
            bot:         tags.and_then(|tags| {
               tags
                  .at("bot_id")
                  .or_else(|| tags.at("botId"))
                  .and_then(|id| id.as_id())
            }),
         })
      })
      .collect()
}

fn person(user: &Tree) -> Option<(u64, String)> {
   let id = user.id("id")?;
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

fn read_app(item: &Tree, roles: &[Role]) -> App {
   let application = item.at("application");
   let bot = application
      .as_ref()
      .and_then(|application| application.at("bot"))
      .and_then(|bot| {
         let id = bot.id("id")?;
         Some((
            id,
            word(&bot, "username").unwrap_or_else(|| format!("Bot {id}")),
         ))
      });
   let name = application
      .as_ref()
      .and_then(|application| word(application, "name"))
      .or_else(|| word(item, "name"))
      .unwrap_or_else(|| "Unnamed app".to_owned());
   let role_id = item.id("role_id");
   let role = roles
      .iter()
      .find(|role| {
         bot.as_ref().is_some_and(|(id, _)| role.bot == Some(*id)) || role_id == Some(role.id)
      })
      .cloned();
   App {
      name,
      bot,
      added_by: item.at("user").and_then(|user| person(&user)),
      scopes: item
         .at("scopes")
         .map(|list| list.items().iter().filter_map(Tree::as_text).collect())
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
   app.role
      .as_ref()
      .is_some_and(|role| role.permissions & ADMINISTRATOR != 0)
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
   let card = build::card(Some(&app.name), Some(accent))?;
   let bot = app.bot.as_ref().map_or_else(
      || "No bot account".to_owned(),
      |(_, name)| format!("Bot account: {name}"),
   );
   build::add(
      &card,
      build::text(&format!("{bot} \u{b7} {}", app.kind), Lettering::Normal),
   );
   if full {
      let added = app.added_by.as_ref().map_or_else(
         || "Added by an unknown person".to_owned(),
         |(_, name)| format!("Added by {name}"),
      );
      build::add(&card, build::text(&added, Lettering::Normal));
   }
   if !app.scopes.is_empty() {
      build::add(
         &card,
         build::text(
            &format!("Can use: {}", app.scopes.join(", ")),
            Lettering::Quiet,
         ),
      );
   }
   match &app.role {
      Some(role) => {
         build::add(
            &card,
            build::text(&format!("Its role: {}", role.name), Lettering::Quiet),
         );
      },
      None => build::add(&card, build::text("No role of its own", Lettering::Quiet)),
   }
   if !risky.is_empty() {
      let badges = build::row(0, Gap::Tiny)?;
      for name in risky {
         build::add(
            &badges,
            build::badge(name, if name == "Administrator" { RED } else { ORANGE }),
         );
      }
      card.put(&badges, None);
   } else if app.role.is_some() {
      let badges = build::row(0, Gap::Tiny)?;
      build::add(&badges, build::badge("No risky permissions", GREY));
      card.put(&badges, None);
   }
   Some(card)
}

fn build(apps: &[App], full: bool) -> Option<(Node, Node)> {
   let root = build::column(ROOT, Gap::Medium)?;
   if !full {
      build::add(
         &root,
         build::text(
            "Only bot roles are shown, because you can't see the server's app list.",
            Lettering::Quiet,
         ),
      );
   }
   let tiles = build::row(0, Gap::Small)?;
   let admins = apps.iter().filter(|app| is_admin(app)).count();
   build::add(
      &tiles,
      build::stat(
         "Apps",
         &apps.len().to_string(),
         Some("bots and integrations"),
         Some(VIOLET),
      ),
   );
   build::add(
      &tiles,
      build::stat(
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
      let top = adders
         .values()
         .max_by_key(|(_, count)| *count)
         .map(|(name, count)| {
            if *count == 1 {
               format!("{name} added 1")
            } else {
               format!("{name} added {count}")
            }
         });
      let people = adders.len();
      build::add(
         &tiles,
         build::stat(
            "Added by",
            &if people == 1 {
               "1 person".to_owned()
            } else {
               format!("{people} people")
            },
            top.as_deref(),
            Some(BLUE),
         ),
      );
   }
   root.put(&tiles, None);
   let scroll = Node::new(
      0,
      &Part::Scroll(Scroll {
         tallest: Some(460),
         columns: 1,
      }),
   )
   .ok()?;
   let list = build::column(0, Gap::Small)?;
   if apps.is_empty() {
      build::add(
         &list,
         build::text("No bots or apps found.", Lettering::Quiet),
      );
   }
   for app in apps {
      build::add(&list, app_card(app, full));
   }
   scroll.put(&list, None);
   root.put(&scroll, None);
   let footer = build::row(0, Gap::Small)?;
   build::add(&footer, build::button(CLOSE, "Close", ButtonLook::Main));
   Some((root, footer))
}

enum Fetched {
   Apps(Vec<Tree>),
   Refused,
   Failed,
}

async fn fetch(guild: u64) -> Fetched {
   match rest::get(format!("/guilds/{guild}/integrations")).await {
      Ok(response) if response.status == 200 => {
         response
            .body
            .tree()
            .map_or(Fetched::Failed, |list| Fetched::Apps(list.items()))
      },
      Ok(response) if response.status == 403 => Fetched::Refused,
      Ok(response) => {
         app::warn(&format!("bot-audit: HTTP {}", response.status));
         Fetched::Failed
      },
      Err(err) => {
         app::warn(&format!("bot-audit: {}", err.name()));
         Fetched::Failed
      },
   }
}

fn rank(apps: &mut [App]) {
   apps.sort_by(|left, right| {
      is_admin(right)
         .cmp(&is_admin(left))
         .then_with(|| {
            dangers(right.role.as_ref())
               .len()
               .cmp(&dangers(left.role.as_ref()).len())
         })
         .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
   });
}

async fn open(guild: u64) {
   screen::toast("Loading bots and apps");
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
         let mut apps = items
            .iter()
            .map(|item| read_app(item, &roles))
            .collect::<Vec<_>>();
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
         roles
            .iter()
            .filter(|role| role.bot.is_some())
            .map(app_from_role)
            .collect()
      },
   };
   match (full, refused, apps.is_empty()) {
      (true, ..) => {},
      (false, true, false) => {
         screen::toast(
            "You need the Manage Server permission to see who added apps. Showing bot roles only",
         );
      },
      (false, true, true) => {
         screen::toast("You need the Manage Server permission to see this server's apps");
         return;
      },
      (false, false, false) => screen::toast("Couldn't load the app list. Showing bot roles only"),
      (false, false, true) => {
         screen::toast("Couldn't load the app list. Try again in a moment");
         return;
      },
   }
   rank(&mut apps);
   let Some((root, footer)) = build(&apps, full) else {
      screen::toast("Couldn't open the app list");
      return;
   };
   let subtitle = match apps.len() {
      1 => format!("{server} \u{b7} 1 app, riskiest first"),
      count => format!("{server} \u{b7} {count} apps, riskiest first"),
   };
   SHOWN.set(None);
   match screen::open_dialog(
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
         app::warn(&format!("bot-audit: dialog: {}", err.name()));
         screen::toast("Couldn't open the app list");
      },
   }
}

struct BotAudit;

#[velacord_sdk::plugin(
   description: "Adds a Bots and apps row to the server menu that shows every bot, who added it and which risky permissions it has",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for BotAudit {
   async fn start() -> Result<(), String> {
      let action = menus::add(MENU, On::Guild, &Row {
         face:       Choice {
            label:  "Bots and apps".to_owned(),
            icon:   Some(Icon::Named("Robot".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      open(id).await;
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if matches!((tag, &event), (CLOSE, Touch::Pressed) | (_, Touch::Closed)) {
         SHOWN.set(None);
      }
   }
}
