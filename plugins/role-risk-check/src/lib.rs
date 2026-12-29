use std::{
   cell::RefCell,
   collections::HashMap,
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

const DANGEROUS: [(u64, &str); 12] = [
   (1 << 3, "Administrator"),
   (1 << 5, "Manage Server"),
   (1 << 28, "Manage Roles"),
   (1 << 2, "Ban Members"),
   (1 << 1, "Kick Members"),
   (1 << 4, "Manage Channels"),
   (1 << 29, "Manage Webhooks"),
   (1 << 17, "Mention Everyone"),
   (1 << 30, "Manage Expressions"),
   (1 << 40, "Timeout Members"),
   (1 << 27, "Manage Nicknames"),
   (1 << 13, "Manage Messages"),
];

struct Role {
   id:          u64,
   name:        String,
   position:    i64,
   permissions: u64,
   managed:     bool,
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

fn cell_number(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Whole(number) => u64::try_from(*number).ok(),
      other => cell_text(Some(other))?.parse().ok(),
   }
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
   .inspect_err(|err| app::note(&format!("role-risk-check: reading the server: {err}")))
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
         Some(Role {
            id:          role.id("id")?,
            name:        role
               .text("name")
               .filter(|name| !name.trim().is_empty())
               .unwrap_or_else(|| "Unnamed role".to_owned()),
            position:    role.whole("position").unwrap_or(0),
            permissions: role.id("permissions").unwrap_or(0),
            managed:     role.truth("managed").unwrap_or(false),
         })
      })
      .collect()
}

async fn member_counts(guild: u64) -> HashMap<u64, u64> {
   let pattern = format!("{guild:020}:%");
   let grouped = past::ask(
      "SELECT j.value, COUNT(*) FROM members m, \
       json_each(json_extract(CAST(m.v AS TEXT), '$.roles')) j \
       WHERE m.k LIKE ? GROUP BY j.value"
         .to_owned(),
      vec![pattern.clone()],
   )
   .await;
   match grouped {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter_map(|row| Some((cell_number(row.first())?, cell_number(row.get(1))?)))
            .collect()
      },
      Err(err) => {
         app::note(&format!(
            "role-risk-check: grouped count failed, counting by hand: {err}"
         ));
         let rows = past::ask(
            "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k LIKE ?"
               .to_owned(),
            vec![pattern],
         )
         .await
         .map(|rows| rows.rows)
         .unwrap_or_default();
         let mut counts = HashMap::new();
         for row in &rows {
            let Some(list) = cell_text(row.first()).and_then(|text| Tree::parse(&text)) else {
               continue;
            };
            for id in list.items().iter().filter_map(Tree::as_id) {
               *counts.entry(id).or_insert(0) += 1;
            }
         }
         counts
      },
   }
}

fn dangers(bits: u64) -> Vec<&'static str> {
   DANGEROUS
      .iter()
      .filter(|(bit, _)| bits & bit != 0)
      .map(|(_, name)| *name)
      .collect()
}

fn badges(bits: u64) -> Option<Node> {
   let row = build::row(0, Gap::Tiny)?;
   for name in dangers(bits) {
      build::add(
         &row,
         build::badge(name, if name == "Administrator" { RED } else { ORANGE }),
      );
   }
   Some(row)
}

fn everyone_card(role: &Role) -> Option<Node> {
   let card = build::card(Some("@everyone"), Some(RED))?;
   build::add(
      &card,
      build::colored(
         "Everyone in this server has these rights, including people who joined a minute ago.",
         Lettering::Label,
         RED,
      ),
   );
   build::add(&card, badges(role.permissions));
   Some(card)
}

fn role_card(role: &Role, members: Option<u64>) -> Option<Node> {
   let admin = role.permissions & ADMINISTRATOR != 0;
   let card = build::card(Some(&role.name), Some(if admin { RED } else { ORANGE }))?;
   let mut facts = Vec::new();
   match members {
      Some(1) => facts.push("At least 1 member has it".to_owned()),
      Some(count) if count > 0 => facts.push(format!("At least {count} members have it")),
      _ => facts.push("No loaded member has it".to_owned()),
   }
   if role.managed {
      facts.push("Belongs to a bot or integration".to_owned());
   }
   build::add(
      &card,
      build::text(&facts.join(" \u{b7} "), Lettering::Normal),
   );
   if admin {
      build::add(
         &card,
         build::text(
            "Administrator allows everything, whatever else is set.",
            Lettering::Quiet,
         ),
      );
   }
   build::add(&card, badges(role.permissions));
   Some(card)
}

fn build(guild: u64, roles: &[Role], counts: &HashMap<u64, u64>) -> Option<(Node, Node)> {
   let root = build::column(ROOT, Gap::Medium)?;
   let everyone = roles.iter().find(|role| role.id == guild);
   let everyone_bits = everyone.map_or(0, |role| role.permissions);
   let mut risky = roles
      .iter()
      .filter(|role| role.id != guild && !dangers(role.permissions).is_empty())
      .collect::<Vec<_>>();
   risky.sort_by(|left, right| right.position.cmp(&left.position));
   let admins = roles
      .iter()
      .filter(|role| role.permissions & ADMINISTRATOR != 0)
      .count();
   let everyone_risks = dangers(everyone_bits).len();
   let tiles = build::row(0, Gap::Small)?;
   build::add(
      &tiles,
      build::stat(
         "Roles",
         &roles.len().to_string(),
         Some(&format!("{} with risky rights", risky.len())),
         Some(VIOLET),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "With admin",
         &admins.to_string(),
         Some("can do anything"),
         Some(if admins > 0 { ORANGE } else { BLUE }),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Risky @everyone rights",
         &everyone_risks.to_string(),
         Some(if everyone_risks == 0 {
            "looks fine"
         } else {
            "everyone has them"
         }),
         Some(if everyone_risks > 0 { RED } else { BLUE }),
      ),
   );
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
   if let Some(everyone) = everyone.filter(|_| everyone_risks > 0) {
      build::add(&list, everyone_card(everyone));
   }
   if risky.is_empty() && everyone_risks == 0 {
      build::add(
         &list,
         build::text("No role has risky rights.", Lettering::Quiet),
      );
   }
   for role in &risky {
      build::add(&list, role_card(role, counts.get(&role.id).copied()));
   }
   build::add(
      &list,
      build::colored(
         "Member counts only include people Discord has loaded, so the real numbers can be higher.",
         Lettering::Quiet,
         GREY,
      ),
   );
   scroll.put(&list, None);
   root.put(&scroll, None);
   let footer = build::row(0, Gap::Small)?;
   build::add(&footer, build::button(CLOSE, "Close", ButtonLook::Main));
   Some((root, footer))
}

async fn open(guild: u64) {
   let row = guild_row(guild).await;
   let server = cell_text(row.first())
      .or_else(|| cell_text(row.get(1)))
      .unwrap_or_else(|| "this server".to_owned());
   let roles = read_roles(cell_text(row.get(2)));
   if roles.is_empty() {
      screen::toast("This server's roles aren't loaded yet. Open the server and try again");
      return;
   }
   let counts = member_counts(guild).await;
   let Some((root, footer)) = build(guild, &roles, &counts) else {
      screen::toast("Couldn't open the role check");
      return;
   };
   SHOWN.set(None);
   match screen::open_dialog(
      &Dialog {
         title:    format!("Role risks in {server}"),
         subtitle: Some(
            "Roles with rights that could hurt the server if misused, highest first".to_owned(),
         ),
         size:     DialogSize::Large,
      },
      &root,
      Some(&footer),
   ) {
      Ok(mounted) => SHOWN.set(Some(mounted)),
      Err(err) => {
         app::warn(&format!("role-risk-check: dialog: {}", err.name()));
         screen::toast("Couldn't open the role check");
      },
   }
}

struct RoleRiskCheck;

#[velacord_sdk::plugin(
   description: "Adds a Role risks row to the server menu that shows which roles, and whether @everyone, have dangerous permissions",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for RoleRiskCheck {
   async fn start() -> Result<(), String> {
      let action = menus::add(MENU, On::Guild, &Row {
         face:       Choice {
            label:  "Role risks".to_owned(),
            icon:   Some(Icon::Named("ShieldUser".to_owned())),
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
