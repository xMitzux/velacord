mod cache;
mod kit;

use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   entities::Message,
   json::Value,
   types::Place,
   ui::{
      Icon,
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Space,
      TextStyle,
      UiError,
      add_menu_action,
      add_message_action,
      open_page,
      toast,
   },
};

use crate::cache::{
   cell_text,
   first_row,
   rows,
};

const MENU: u32 = 1;
const PAGE_ROOT: u32 = 10;
const MOST_LISTED: usize = 150;
const GOLD: u32 = 0xF0B2_32;
const RED: u32 = 0xED42_45;
const BLUE: u32 = 0x5865_F2;
const GREY: u32 = 0x9499_A0;

const KICK: u64 = 1 << 1;
const BAN: u64 = 1 << 2;
const ADMINISTRATOR: u64 = 1 << 3;
const MANAGE_SERVER: u64 = 1 << 5;
const MANAGE_MESSAGES: u64 = 1 << 13;
const MANAGE_ROLES: u64 = 1 << 28;
const TIME_OUT: u64 = 1 << 40;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
   Admin,
   Moderator,
}

struct StaffRole {
   id:       u64,
   name:     String,
   color:    u32,
   position: i64,
   rank:     Rank,
   powers:   Vec<&'static str>,
   managed:  bool,
}

struct Person {
   name:  String,
   rank:  Rank,
   role:  String,
   color: u32,
   bot:   bool,
}

struct Page {
   _mounted: Mounted,
   _root:    Node,
}

thread_local! {
   static ROW: RefCell<Option<Action>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn bits(value: Option<Value>) -> u64 {
   let Some(value) = value else {
      return 0;
   };
   value
      .text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.unsigned())
      .unwrap_or(0)
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.text().and_then(|text| text.trim().parse().ok()).or_else(|| value.unsigned())
}

fn powers_of(permissions: u64) -> Vec<&'static str> {
   [
      (ADMINISTRATOR, "Administrator"),
      (MANAGE_SERVER, "Manage server"),
      (MANAGE_ROLES, "Manage roles"),
      (BAN, "Ban"),
      (KICK, "Kick"),
      (TIME_OUT, "Time out"),
      (MANAGE_MESSAGES, "Delete messages"),
   ]
   .into_iter()
   .filter(|(bit, _)| permissions & bit != 0)
   .map(|(_, name)| name)
   .collect()
}

fn rank_of(permissions: u64) -> Option<Rank> {
   if permissions & (ADMINISTRATOR | MANAGE_SERVER) != 0 {
      Some(Rank::Admin)
   } else if permissions & (BAN | KICK | TIME_OUT | MANAGE_MESSAGES | MANAGE_ROLES) != 0 {
      Some(Rank::Moderator)
   } else {
      None
   }
}

fn role_color(role: &Value) -> u32 {
   let plain = role.get("color").and_then(|color| color.unsigned()).unwrap_or(0);
   let primary = role
      .get("colors")
      .and_then(|colors| colors.get("primary_color"))
      .and_then(|color| color.unsigned())
      .unwrap_or(0);
   u32::try_from(if plain != 0 { plain } else { primary }).unwrap_or(0) & 0x00FF_FFFF
}

fn staff_roles(guild: u64, server: &Value) -> Vec<StaffRole> {
   let mut found: Vec<StaffRole> = server
      .get("roles")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .filter_map(|role| {
         let id = id_of(role.get("id"))?;
         if id == guild {
            return None;
         }
         let permissions = bits(role.get("permissions"));
         Some(StaffRole {
            id,
            name: role.get("name").and_then(|name| name.text()).unwrap_or_else(|| "Unnamed role".to_owned()),
            color: role_color(role),
            position: role.get("position").and_then(|position| position.integer()).unwrap_or(0),
            rank: rank_of(permissions)?,
            powers: powers_of(permissions),
            managed: role.get("managed").and_then(|flag| flag.boolean()).unwrap_or(false),
         })
      })
      .collect();
   found.sort_by_key(|role| std::cmp::Reverse(role.position));
   found
}

async fn staff_people(guild: u64, roles: &[StaffRole]) -> Vec<Person> {
   let found = rows(
      "SELECT json_extract(CAST(v AS TEXT), '$.roles'), json_extract(CAST(v AS TEXT), '$.nick'), \
       json_extract(CAST(v AS TEXT), '$.user.global_name'), json_extract(CAST(v AS TEXT), '$.user.username'), \
       json_extract(CAST(v AS TEXT), '$.user.bot') FROM members WHERE k LIKE ?",
      vec![format!("{guild:020}:%")],
   )
   .await;
   let by_id: HashMap<u64, &StaffRole> = roles.iter().map(|role| (role.id, role)).collect();
   let mut people: Vec<(i64, Person)> = Vec::new();
   for row in &found {
      let Some(list) = cell_text(row.first()).and_then(|text| Value::parse(&text)) else {
         continue;
      };
      let best = list
         .items()
         .into_iter()
         .filter_map(|role| by_id.get(&id_of(Some(role))?).copied())
         .min_by_key(|role| (role.rank, std::cmp::Reverse(role.position)));
      let Some(best) = best else {
         continue;
      };
      let name = cell_text(row.get(1))
         .or_else(|| cell_text(row.get(2)))
         .or_else(|| cell_text(row.get(3)))
         .unwrap_or_else(|| "Unknown member".to_owned());
      let bot = cell_text(row.get(4)).is_some_and(|flag| flag == "1" || flag == "true");
      people.push((best.position, Person {
         name,
         rank: best.rank,
         role: best.name.clone(),
         color: best.color,
         bot,
      }));
   }
   people.sort_by(|(left_position, left), (right_position, right)| {
      left.rank
         .cmp(&right.rank)
         .then(right_position.cmp(left_position))
         .then(left.name.to_lowercase().cmp(&right.name.to_lowercase()))
   });
   people.into_iter().map(|(_, person)| person).collect()
}

fn person_line(person: &Person) -> Option<Node> {
   let line = kit::row(0, Space::Sm)?;
   kit::add(&line, kit::text(&person.name, TextStyle::Body));
   let color = if person.color == 0 { GREY } else { person.color };
   kit::add(&line, kit::badge(&person.role, color));
   if person.bot {
      kit::add(&line, kit::badge("Bot", BLUE));
   }
   Some(line)
}

async fn owner_name(guild: u64, owner: u64) -> String {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.nick'), json_extract(CAST(v AS TEXT), '$.user.global_name'), \
       json_extract(CAST(v AS TEXT), '$.user.username') FROM members WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}:{owner:020}")],
   )
   .await;
   if let Some(name) = cell_text(row.first()).or_else(|| cell_text(row.get(1))).or_else(|| cell_text(row.get(2))) {
      return name;
   }
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), '$.username') \
       FROM users WHERE k = ? LIMIT 1",
      vec![format!("{owner:020}")],
   )
   .await;
   cell_text(row.first())
      .or_else(|| cell_text(row.get(1)))
      .unwrap_or_else(|| format!("User {owner}"))
}

async fn open_team(guild: u64) {
   let row = first_row("SELECT CAST(v AS TEXT) FROM guilds WHERE k = ? LIMIT 1", vec![format!("{guild:020}")]).await;
   let Some(server) = cell_text(row.first()).and_then(|text| Value::parse(&text)) else {
      toast("This server isn't loaded yet. Open it once and try again");
      return;
   };
   let properties = server.get("properties");
   let name = properties
      .as_ref()
      .and_then(|properties| properties.get("name"))
      .and_then(|name| name.text())
      .unwrap_or_else(|| "this server".to_owned());
   let owner = properties.as_ref().and_then(|properties| id_of(properties.get("owner_id")));
   let roles = staff_roles(guild, &server);
   let people = staff_people(guild, &roles).await;
   let owner = match owner {
      Some(owner) => Some(owner_name(guild, owner).await),
      None => None,
   };
   PAGE.set(None);
   let page = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let stats = kit::row(0, Space::Sm)?;
      let admins = people.iter().filter(|person| person.rank == Rank::Admin && !person.bot).count();
      let moderators = people.iter().filter(|person| person.rank == Rank::Moderator && !person.bot).count();
      kit::add(&stats, kit::stat("Owner", owner.as_deref().unwrap_or("Unknown"), None, Some(GOLD)));
      kit::add(&stats, kit::stat("Admins", &admins.to_string(), Some("Loaded on this device"), Some(RED)));
      kit::add(&stats, kit::stat("Moderators", &moderators.to_string(), Some("Loaded on this device"), Some(BLUE)));
      root.insert(&stats, None);
      kit::add(
         &root,
         kit::text(
            "Discord only loads part of a big server's member list, so some team members may be missing. Roles below are complete.",
            TextStyle::Muted,
         ),
      );
      let holder = kit::scroll()?;
      let list = kit::column(0, Space::Md)?;
      for (rank, title) in [(Rank::Admin, "Admins"), (Rank::Moderator, "Moderators")] {
         let humans: Vec<&Person> = people.iter().filter(|person| person.rank == rank && !person.bot).collect();
         let card = kit::card(Some(title), Some(if rank == Rank::Admin { RED } else { BLUE }))?;
         if humans.is_empty() {
            kit::add(&card, kit::text("Nobody loaded on this device", TextStyle::Muted));
         }
         for person in humans.iter().take(MOST_LISTED) {
            kit::add(&card, person_line(person));
         }
         list.insert(&card, None);
      }
      let bots: Vec<&Person> = people.iter().filter(|person| person.bot).collect();
      if !bots.is_empty() {
         let card = kit::card(Some("Bots with moderator powers"), Some(GREY))?;
         for person in bots.iter().take(MOST_LISTED) {
            kit::add(&card, person_line(person));
         }
         list.insert(&card, None);
      }
      let card = kit::card(Some("Team roles"), None)?;
      if roles.is_empty() {
         kit::add(&card, kit::text("No role has moderator powers", TextStyle::Muted));
      }
      for role in roles.iter().take(MOST_LISTED) {
         let block = kit::column(0, Space::Xs)?;
         let head = kit::row(0, Space::Sm)?;
         if role.color == 0 {
            kit::add(&head, kit::text(&role.name, TextStyle::Label));
         } else {
            kit::add(&head, kit::tinted(&role.name, TextStyle::Label, role.color));
         }
         if role.managed {
            kit::add(&head, kit::badge("Managed by an app", GREY));
         }
         block.insert(&head, None);
         kit::add(&block, kit::text(&role.powers.join(" · "), TextStyle::Muted));
         card.insert(&block, None);
      }
      list.insert(&card, None);
      holder.insert(&list, None);
      root.insert(&holder, None);
      let mounted = open_page(&format!("Team of {name}"), &root).ok()?;
      Some(Page {
         _mounted: mounted,
         _root:    root,
      })
   })();
   match page {
      Some(page) => PAGE.set(Some(page)),
      None => toast("Couldn't open the server team"),
   }
}

struct ServerStaff;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Adds a Server team row to the server menu that shows the owner, admins and moderators, so you know who to ask for help",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ServerStaff {
   async fn init() -> Result<(), String> {
      let entry = MenuAction {
         row:         Choice {
            label:  "Server team".to_owned(),
            icon:   Some(Icon::Mana("ShieldUser".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      };
      let action = match add_menu_action(MENU, MenuTarget::Guild, &entry) {
         Err(UiError::NotOnThisPlatform) => {
            add_message_action(MENU, &MenuAction {
               conditional: true,
               ..entry
            })
         },
         placed => placed,
      }
      .map_err(|err| err.name().to_owned())?;
      ROW.set(Some(action));
      Ok(())
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      open_team(id).await;
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => open_team(guild).await,
         None => toast("This message is not in a server"),
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if tag == PAGE_ROOT && matches!(event, Event::Dismissed) {
         PAGE.set(None);
      }
   }
}
