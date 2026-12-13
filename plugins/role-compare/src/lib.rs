use std::cell::RefCell;

use velacord::plugin::{
   commands::{
      Argument,
      Command,
      Outcome,
      Parameter,
      ParameterKind,
      Value as CommandValue,
      declare,
   },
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
   types::Place,
};

const ADMINISTRATOR: u64 = 1 << 3;
const MOST_LETTERS: usize = 1900;

const PERMISSIONS: [(u32, &str); 52] = [
   (3, "Administrator"),
   (5, "Manage Server"),
   (28, "Manage Roles"),
   (4, "Manage Channels"),
   (2, "Ban Members"),
   (1, "Kick Members"),
   (40, "Timeout Members"),
   (29, "Manage Webhooks"),
   (30, "Manage Expressions"),
   (43, "Create Expressions"),
   (13, "Manage Messages"),
   (34, "Manage Threads"),
   (27, "Manage Nicknames"),
   (33, "Manage Events"),
   (44, "Create Events"),
   (17, "Mention @everyone, @here and all roles"),
   (7, "View Audit Log"),
   (19, "View Server Insights"),
   (41, "View Server Subscription Insights"),
   (10, "View Channels"),
   (0, "Create Invite"),
   (26, "Change Nickname"),
   (11, "Send Messages"),
   (38, "Send Messages in Threads"),
   (35, "Create Public Threads"),
   (36, "Create Private Threads"),
   (14, "Embed Links"),
   (15, "Attach Files"),
   (6, "Add Reactions"),
   (18, "Use External Emoji"),
   (37, "Use External Stickers"),
   (51, "Pin Messages"),
   (52, "Bypass Slowmode"),
   (16, "Read Message History"),
   (12, "Send Text-to-Speech Messages"),
   (46, "Send Voice Messages"),
   (49, "Create Polls"),
   (31, "Use Application Commands"),
   (50, "Use External Apps"),
   (20, "Connect"),
   (21, "Speak"),
   (9, "Video"),
   (39, "Use Activities"),
   (42, "Use Soundboard"),
   (45, "Use External Sounds"),
   (25, "Use Voice Activity"),
   (8, "Priority Speaker"),
   (22, "Mute Members"),
   (23, "Deafen Members"),
   (24, "Move Members"),
   (48, "Set Voice Channel Status"),
   (32, "Request to Speak"),
];

struct Role {
   id:          u64,
   name:        String,
   position:    i64,
   permissions: u64,
   color:       u64,
   hoist:       bool,
   mentionable: bool,
}

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

async fn cached_roles(guild: u64) -> Result<Vec<Role>, String> {
   let rows = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM guilds WHERE k = ? LIMIT 1".to_owned(),
      vec![format!("{guild:020}")],
   )
   .await?;
   let Some(value) = rows
      .rows
      .first()
      .and_then(|row| cell_text(row.first()))
      .and_then(|text| Value::parse(&text))
   else {
      return Ok(Vec::new());
   };
   let items = match value.kind() {
      JsonKind::Array => value.items(),
      JsonKind::Object => value.entries().into_iter().map(|(_, role)| role).collect(),
      _ => Vec::new(),
   };
   Ok(items
      .iter()
      .filter_map(|role| {
         let flag = |key: &str| role.get(key).and_then(|flag| flag.boolean()).unwrap_or(false);
         let color = role
            .get("color")
            .and_then(|color| color.unsigned())
            .filter(|color| *color != 0)
            .or_else(|| {
               role
                  .get("colors")
                  .and_then(|colors| colors.get("primary_color"))
                  .and_then(|color| color.unsigned())
            })
            .unwrap_or(0);
         Some(Role {
            id: role.get("id")?.unsigned()?,
            name: role
               .get("name")
               .and_then(|name| name.text())
               .filter(|name| !name.trim().is_empty())
               .unwrap_or_else(|| "Unnamed role".to_owned()),
            position: role.get("position").and_then(|at| at.integer()).unwrap_or(0),
            permissions: role.get("permissions").and_then(|bits| bits.unsigned()).unwrap_or(0),
            color,
            hoist: flag("hoist"),
            mentionable: flag("mentionable"),
         })
      })
      .collect())
}

fn names(bits: u64) -> Vec<&'static str> {
   PERMISSIONS
      .iter()
      .filter(|(bit, _)| bits & (1u64 << bit) != 0)
      .map(|(_, name)| *name)
      .collect()
}

fn known_count(bits: u64) -> usize {
   names(bits).len()
}

fn listed(bits: u64) -> String {
   let list = names(bits);
   if list.is_empty() {
      "nothing extra".to_owned()
   } else {
      list.join(", ")
   }
}

fn yes_no(on: bool) -> &'static str {
   if on { "yes" } else { "no" }
}

fn color_text(color: u64) -> String {
   if color == 0 {
      "no color".to_owned()
   } else {
      format!("#{color:06X}")
   }
}

fn display(role: &Role, guild: u64) -> String {
   if role.id == guild {
      "@everyone".to_owned()
   } else {
      format!("**{}**", role.name.replace('*', ""))
   }
}

fn compare(first: &Role, second: &Role, guild: u64) -> String {
   let (a, b) = (display(first, guild), display(second, guild));
   let mut lines = vec![format!("Comparing {a} and {b}")];
   let only_first = first.permissions & !second.permissions;
   let only_second = second.permissions & !first.permissions;
   let both = first.permissions & second.permissions;
   if only_first == 0 && only_second == 0 {
      lines.push("They have exactly the same permissions.".to_owned());
   } else {
      lines.push(format!("Only {a} has: {}", listed(only_first)));
      lines.push(format!("Only {b} has: {}", listed(only_second)));
   }
   lines.push(match known_count(both) {
      0 => "They share no permissions.".to_owned(),
      1 => "Both have 1 permission.".to_owned(),
      count => format!("Both have {count} permissions."),
   });
   for role in [first, second] {
      if role.permissions & ADMINISTRATOR != 0 {
         lines.push(format!(
            "{} has Administrator, so it can do everything anyway.",
            display(role, guild)
         ));
      }
   }
   lines.push(match first.position.cmp(&second.position) {
      std::cmp::Ordering::Greater => format!("{a} is higher in the role list ({} vs {}).", first.position, second.position),
      std::cmp::Ordering::Less => format!("{b} is higher in the role list ({} vs {}).", second.position, first.position),
      std::cmp::Ordering::Equal => "Both sit at the same place in the role list.".to_owned(),
   });
   if first.color == second.color {
      lines.push(format!("Color: both {}.", color_text(first.color)));
   } else {
      lines.push(format!(
         "Color: {a} {}, {b} {}.",
         color_text(first.color),
         color_text(second.color)
      ));
   }
   if first.hoist == second.hoist {
      lines.push(format!("Shown separately in the member list: {} for both.", yes_no(first.hoist)));
   } else {
      lines.push(format!(
         "Shown separately in the member list: {a} {}, {b} {}.",
         yes_no(first.hoist),
         yes_no(second.hoist)
      ));
   }
   if first.mentionable == second.mentionable {
      lines.push(format!("Anyone can mention it: {} for both.", yes_no(first.mentionable)));
   } else {
      lines.push(format!(
         "Anyone can mention it: {a} {}, {b} {}.",
         yes_no(first.mentionable),
         yes_no(second.mentionable)
      ));
   }
   let mut text = lines.join("\n");
   if text.len() > MOST_LETTERS {
      let mut cut = MOST_LETTERS;
      while !text.is_char_boundary(cut) {
         cut -= 1;
      }
      text.truncate(cut);
      text.push('\u{2026}');
   }
   text
}

fn role_argument(arguments: &[Argument], name: &str) -> Option<u64> {
   arguments.iter().find(|argument| argument.name == name).and_then(|argument| {
      match argument.value {
         CommandValue::Role(role) => Some(role),
         _ => None,
      }
   })
}

struct RoleCompare;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Adds /rolecompare, which shows how two roles differ in permissions, position, color and more",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for RoleCompare {
   async fn init() -> Result<(), String> {
      let parameter = |name: &str, description: &str| {
         Parameter {
            name:        name.to_owned(),
            description: description.to_owned(),
            kind:        ParameterKind::Role,
            required:    true,
         }
      };
      let command = declare(
         0,
         "rolecompare",
         "Shows how two roles differ",
         None,
         &[
            parameter("first", "The first role"),
            parameter("second", "The role to compare it with"),
         ],
      )
      .map_err(|err| format!("no /rolecompare: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn command_with(_tag: u32, arguments: Vec<Argument>, place: Place) -> Outcome {
      let Some(guild) = place.guild else {
         return Outcome::Reply("Roles only exist in servers. Use /rolecompare inside a server.".to_owned());
      };
      let (Some(first), Some(second)) = (
         role_argument(&arguments, "first"),
         role_argument(&arguments, "second"),
      ) else {
         return Outcome::Reply("Pick two roles to compare.".to_owned());
      };
      if first == second {
         return Outcome::Reply("That's the same role twice. Pick two different roles.".to_owned());
      }
      let roles = match cached_roles(guild).await {
         Ok(roles) => roles,
         Err(err) => {
            write(Level::Warn, &format!("role-compare: {err}"));
            return Outcome::Reply("Couldn't read this server's roles. Try again in a moment.".to_owned());
         },
      };
      let find = |id: u64| roles.iter().find(|role| role.id == id);
      match (find(first), find(second)) {
         (Some(first), Some(second)) => Outcome::Reply(compare(first, second, guild)),
         _ => {
            Outcome::Reply(
               "One of these roles isn't loaded yet. Open the server's role list or member list \
                and try again."
                  .to_owned(),
            )
         },
      }
   }
}
