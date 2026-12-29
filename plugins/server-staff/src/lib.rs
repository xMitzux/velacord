mod cache;
use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Tree,
   Trouble,
   build,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      On,
      Row,
   },
   screen::{
      self,
      Shown,
   },
   view::{
      Gap,
      Lettering,
      Node,
      Touch,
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
   _mounted: Shown,
   _root:    Node,
}

thread_local! {
   static ROW: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn bits(value: Option<Tree>) -> u64 {
   let Some(value) = value else {
      return 0;
   };
   value
      .as_text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.as_id())
      .unwrap_or(0)
}

fn id_of(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value
      .as_text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.as_id())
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

fn role_color(role: &Tree) -> u32 {
   let plain = role.id("color").unwrap_or(0);
   let primary = role.id("colors/primary_color").unwrap_or(0);
   u32::try_from(if plain != 0 { plain } else { primary }).unwrap_or(0) & 0x00FF_FFFF
}

fn staff_roles(guild: u64, server: &Tree) -> Vec<StaffRole> {
   let mut found: Vec<StaffRole> = server
      .list("roles")
      .iter()
      .filter_map(|role| {
         let id = id_of(role.at("id"))?;
         if id == guild {
            return None;
         }
         let permissions = bits(role.at("permissions"));
         Some(StaffRole {
            id,
            name: role
               .text("name")
               .unwrap_or_else(|| "Unnamed role".to_owned()),
            color: role_color(role),
            position: role.whole("position").unwrap_or(0),
            rank: rank_of(permissions)?,
            powers: powers_of(permissions),
            managed: role.truth("managed").unwrap_or(false),
         })
      })
      .collect();
   found.sort_by_key(|role| std::cmp::Reverse(role.position));
   found
}

async fn staff_people(guild: u64, roles: &[StaffRole]) -> Vec<Person> {
   let found = rows(
      "SELECT json_extract(CAST(m.v AS TEXT), '$.roles'), json_extract(CAST(m.v AS TEXT), '$.nick'), \
       json_extract(CAST(u.v AS TEXT), '$.global_name'), json_extract(CAST(u.v AS TEXT), '$.username'), \
       json_extract(CAST(u.v AS TEXT), '$.bot') FROM members m LEFT JOIN users u ON u.k = substr(m.k, 22) \
       WHERE m.k LIKE ?",
      vec![format!("{guild:020}:%")],
   )
   .await;
   let by_id: HashMap<u64, &StaffRole> = roles.iter().map(|role| (role.id, role)).collect();
   let mut people: Vec<(i64, Person)> = Vec::new();
   for row in &found {
      let Some(list) = cell_text(row.first()).and_then(|text| Tree::parse(&text)) else {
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
      left
         .rank
         .cmp(&right.rank)
         .then(right_position.cmp(left_position))
         .then(left.name.to_lowercase().cmp(&right.name.to_lowercase()))
   });
   people.into_iter().map(|(_, person)| person).collect()
}

fn person_line(person: &Person) -> Option<Node> {
   let line = build::row(0, Gap::Small)?;
   build::add(&line, build::text(&person.name, Lettering::Normal));
   let color = if person.color == 0 {
      GREY
   } else {
      person.color
   };
   build::add(&line, build::badge(&person.role, color));
   if person.bot {
      build::add(&line, build::badge("Bot", BLUE));
   }
   Some(line)
}

async fn owner_name(guild: u64, owner: u64) -> String {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.nick') FROM members WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}:{owner:020}")],
   )
   .await;
   if let Some(name) = cell_text(row.first()) {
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
   let row = first_row(
      "SELECT CAST(v AS TEXT) FROM guilds WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}")],
   )
   .await;
   let Some(server) = cell_text(row.first()).and_then(|text| Tree::parse(&text)) else {
      screen::toast("This server isn't loaded yet. Open it once and try again");
      return;
   };
   let properties = server.at("properties");
   let name = properties
      .as_ref()
      .and_then(|properties| properties.at("name"))
      .and_then(|name| name.as_text())
      .unwrap_or_else(|| "this server".to_owned());
   let owner = properties
      .as_ref()
      .and_then(|properties| id_of(properties.at("owner_id")));
   let roles = staff_roles(guild, &server);
   let people = staff_people(guild, &roles).await;
   let owner = match owner {
      Some(owner) => Some(owner_name(guild, owner).await),
      None => None,
   };
   PAGE.set(None);
   let page = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let stats = build::row(0, Gap::Small)?;
      let admins = people
         .iter()
         .filter(|person| person.rank == Rank::Admin && !person.bot)
         .count();
      let moderators = people
         .iter()
         .filter(|person| person.rank == Rank::Moderator && !person.bot)
         .count();
      build::add(
         &stats,
         build::stat(
            "Owner",
            owner.as_deref().unwrap_or("Unknown"),
            None,
            Some(GOLD),
         ),
      );
      build::add(
         &stats,
         build::stat(
            "Admins",
            &admins.to_string(),
            Some("Loaded on this device"),
            Some(RED),
         ),
      );
      build::add(
         &stats,
         build::stat(
            "Moderators",
            &moderators.to_string(),
            Some("Loaded on this device"),
            Some(BLUE),
         ),
      );
      root.put(&stats, None);
      build::add(
         &root,
         build::text(
            "Discord only loads part of a big server's member list, so some team members may be missing. Roles below are complete.",
            Lettering::Quiet,
         ),
      );
      let holder = build::scroll()?;
      let list = build::column(0, Gap::Medium)?;
      for (rank, title) in [(Rank::Admin, "Admins"), (Rank::Moderator, "Moderators")] {
         let humans: Vec<&Person> = people
            .iter()
            .filter(|person| person.rank == rank && !person.bot)
            .collect();
         let card = build::card(
            Some(title),
            Some(if rank == Rank::Admin { RED } else { BLUE }),
         )?;
         if humans.is_empty() {
            build::add(
               &card,
               build::text("Nobody loaded on this device", Lettering::Quiet),
            );
         }
         for person in humans.iter().take(MOST_LISTED) {
            build::add(&card, person_line(person));
         }
         list.put(&card, None);
      }
      let bots: Vec<&Person> = people.iter().filter(|person| person.bot).collect();
      if !bots.is_empty() {
         let card = build::card(Some("Bots with moderator powers"), Some(GREY))?;
         for person in bots.iter().take(MOST_LISTED) {
            build::add(&card, person_line(person));
         }
         list.put(&card, None);
      }
      let card = build::card(Some("Team roles"), None)?;
      if roles.is_empty() {
         build::add(
            &card,
            build::text("No role has moderator powers", Lettering::Quiet),
         );
      }
      for role in roles.iter().take(MOST_LISTED) {
         let block = build::column(0, Gap::Tiny)?;
         let head = build::row(0, Gap::Small)?;
         if role.color == 0 {
            build::add(&head, build::text(&role.name, Lettering::Label));
         } else {
            build::add(
               &head,
               build::colored(&role.name, Lettering::Label, role.color),
            );
         }
         if role.managed {
            build::add(&head, build::badge("Managed by an app", GREY));
         }
         block.put(&head, None);
         build::add(
            &block,
            build::text(&role.powers.join(" · "), Lettering::Quiet),
         );
         card.put(&block, None);
      }
      list.put(&card, None);
      holder.put(&list, None);
      root.put(&holder, None);
      let mounted = screen::open_page(&format!("Team of {name}"), &root).ok()?;
      Some(Page {
         _mounted: mounted,
         _root:    root,
      })
   })();
   match page {
      Some(page) => PAGE.set(Some(page)),
      None => screen::toast("Couldn't open the server team"),
   }
}

struct ServerStaff;

#[velacord_sdk::plugin(
   description: "Adds a Server team row to the server menu that shows the owner, admins and moderators, so you know who to ask for help",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ServerStaff {
   async fn start() -> Result<(), String> {
      let entry = Row {
         face:       Choice {
            label:  "Server team".to_owned(),
            icon:   Some(Icon::Named("ShieldUser".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      };
      let action = match menus::add(MENU, On::Guild, &entry) {
         Err(Trouble::OtherSystem) => {
            menus::add(MENU, Menu::Message, &Row {
               asks_first: true,
               ..entry
            })
         },
         placed => placed,
      }
      .map_err(|err| err.name().to_owned())?;
      ROW.set(Some(action));
      Ok(())
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      open_team(id).await;
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => open_team(guild).await,
         None => screen::toast("This message is not in a server"),
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if tag == PAGE_ROOT && matches!(event, Touch::Closed) {
         PAGE.set(None);
      }
   }
}
