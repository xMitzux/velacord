use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   app,
   commands::{
      self,
      Call,
      Command,
      Field,
      Form,
      Given,
      Takes,
   },
   data,
   past::{
      self,
      Cell,
   },
   rights::{
      Named,
      named,
   },
};

const ADMINISTRATOR: u64 = 1 << 3;
const MOST_LETTERS: usize = 1900;

const PERMISSIONS: [Named; 52] = named([
   3, 5, 28, 4, 2, 1, 40, 29, 30, 43, 13, 34, 27, 33, 44, 17, 7, 19, 41, 10, 0, 26, 11, 38, 35, 36,
   14, 15, 6, 18, 37, 51, 52, 16, 12, 46, 49, 31, 50, 20, 21, 9, 39, 42, 45, 25, 8, 22, 23, 24, 48,
   32,
]);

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

fn parsed(cell: &Cell) -> Option<Tree> {
   match cell {
      Cell::Text(text) => Tree::parse(text),
      Cell::Bytes(bytes) => Tree::parse(std::str::from_utf8(bytes).ok()?),
      _ => None,
   }
}

async fn cached_roles(guild: u64) -> Result<Vec<Role>, String> {
   let rows = past::ask(
      "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM guilds WHERE k = ? LIMIT 1".to_owned(),
      vec![format!("{guild:020}")],
   )
   .await?;
   let Some(value) = rows.rows.first().and_then(|row| parsed(row.first()?)) else {
      return Ok(Vec::new());
   };
   let items = match value.sort() {
      data::Kind::List => value.items(),
      data::Kind::Object => value.entries().into_iter().map(|(_, role)| role).collect(),
      _ => Vec::new(),
   };
   Ok(items
      .iter()
      .filter_map(|role| {
         let flag = |key: &str| {
            role
               .field(key)
               .and_then(|flag| flag.as_truth())
               .unwrap_or(false)
         };
         let color = role
            .id("color")
            .filter(|color| *color != 0)
            .or_else(|| role.id("colors/primary_color"))
            .unwrap_or(0);
         Some(Role {
            id: role.id("id")?,
            name: role
               .text("name")
               .filter(|name| !name.trim().is_empty())
               .unwrap_or_else(|| "Unnamed role".to_owned()),
            position: role.whole("position").unwrap_or(0),
            permissions: role.id("permissions").unwrap_or(0),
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
      std::cmp::Ordering::Greater => {
         format!(
            "{a} is higher in the role list ({} vs {}).",
            first.position, second.position
         )
      },
      std::cmp::Ordering::Less => {
         format!(
            "{b} is higher in the role list ({} vs {}).",
            second.position, first.position
         )
      },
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
      lines.push(format!(
         "Shown separately in the member list: {} for both.",
         yes_no(first.hoist)
      ));
   } else {
      lines.push(format!(
         "Shown separately in the member list: {a} {}, {b} {}.",
         yes_no(first.hoist),
         yes_no(second.hoist)
      ));
   }
   if first.mentionable == second.mentionable {
      lines.push(format!(
         "Anyone can mention it: {} for both.",
         yes_no(first.mentionable)
      ));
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

fn role_argument(arguments: &[(String, Given)], name: &str) -> Option<u64> {
   arguments
      .iter()
      .find(|argument| argument.0 == name)
      .and_then(|argument| {
         match argument.1 {
            commands::Given::Role(role) => Some(role),
            _ => None,
         }
      })
}

struct RoleCompare;

#[velacord_sdk::plugin(
   description: "Adds /rolecompare, which shows how two roles differ in permissions, position, color and more",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for RoleCompare {
   async fn start() -> Result<(), String> {
      let parameter = |name: &str, description: &str| {
         Field {
            name: name.to_owned(),
            about: description.to_owned(),
            takes: Takes::Role,
            needed: true,
            ..Field::default()
         }
      };
      let command = commands::add(
         0u32,
         "rolecompare",
         "Shows how two roles differ",
         None,
         &Form::Fields(vec![
            parameter("first", "The first role"),
            parameter("second", "The role to compare it with"),
         ]),
      )
      .map_err(|err| format!("no /rolecompare: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn run(
      _tag: u32,
      Call {
         given: arguments,
         spot: place,
         ..
      }: Call,
   ) -> commands::Answer {
      let Some(guild) = place.guild else {
         return commands::Answer::Reply(
            "Roles only exist in servers. Use /rolecompare inside a server.".to_owned(),
         );
      };
      let (Some(first), Some(second)) = (
         role_argument(&arguments, "first"),
         role_argument(&arguments, "second"),
      ) else {
         return commands::Answer::Reply("Pick two roles to compare.".to_owned());
      };
      if first == second {
         return commands::Answer::Reply(
            "That's the same role twice. Pick two different roles.".to_owned(),
         );
      }
      let roles = match cached_roles(guild).await {
         Ok(roles) => roles,
         Err(err) => {
            app::warn(&format!("role-compare: {err}"));
            return commands::Answer::Reply(
               "Couldn't read this server's roles. Try again in a moment.".to_owned(),
            );
         },
      };
      let find = |id: u64| roles.iter().find(|role| role.id == id);
      match (find(first), find(second)) {
         (Some(first), Some(second)) => commands::Answer::Reply(compare(first, second, guild)),
         _ => {
            commands::Answer::Reply(
               "One of these roles isn't loaded yet. Open the server's role list or member list \
                and try again."
                  .to_owned(),
            )
         },
      }
   }
}
