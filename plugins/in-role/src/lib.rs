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
      Kind,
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
   ui::toast,
};

const MOST_LETTERS: usize = 1700;

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()).filter(|text| !text.is_empty()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok().filter(|text| !text.is_empty()),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

fn has_role(member: &Value, role: u64) -> bool {
   member
      .get("roles")
      .filter(|roles| roles.kind() == Kind::Array)
      .is_some_and(|roles| {
         roles.items().iter().any(|item| {
            item.text().and_then(|id| id.parse::<u64>().ok()).or_else(|| item.unsigned()) == Some(role)
         })
      })
}

async fn members_with(guild: u64, role: u64) -> Result<Vec<String>, String> {
   let rows = sql(
      "SELECT m.k, CAST(m.v AS TEXT), json_extract(CAST(u.v AS TEXT), '$.global_name'), \
       json_extract(CAST(u.v AS TEXT), '$.username') FROM members m LEFT JOIN users u ON u.k = \
       substr(m.k, 22) WHERE m.k LIKE ?"
         .to_owned(),
      vec![format!("{guild:020}:%")],
   )
   .await?;
   let mut names = Vec::new();
   for row in &rows.rows {
      let Some(member) = cell_text(row.get(1)).and_then(|text| Value::parse(&text)) else {
         continue;
      };
      if !has_role(&member, role) {
         continue;
      }
      let user = cell_text(row.first())
         .and_then(|key| key.split_once(':').and_then(|(_, user)| user.parse::<u64>().ok()));
      let nick = member.get("nick").and_then(|nick| nick.text()).filter(|nick| !nick.is_empty());
      let name = nick
         .or_else(|| cell_text(row.get(2)))
         .or_else(|| cell_text(row.get(3)))
         .or_else(|| user.map(|user| format!("<@{user}>")))
         .unwrap_or_else(|| "someone".to_owned());
      names.push(name);
   }
   names.sort_by_key(|name| name.to_lowercase());
   Ok(names)
}

fn listing(names: &[String]) -> String {
   let mut out = String::new();
   let mut shown = 0;
   for name in names {
      let piece = if out.is_empty() { name.clone() } else { format!(", {name}") };
      if out.len() + piece.len() > MOST_LETTERS {
         break;
      }
      out.push_str(&piece);
      shown += 1;
   }
   let rest = names.len() - shown;
   if rest > 0 {
      out.push_str(&format!(" and {rest} more"));
   }
   out
}

struct InRole;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Lists who has a role in a server with /inrole",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for InRole {
   async fn init() -> Result<(), String> {
      let command = declare(
         0,
         "inrole",
         "Lists the members who have a role",
         None,
         &[Parameter {
            name:        "role".to_owned(),
            description: "The role to look up".to_owned(),
            kind:        ParameterKind::Role,
            required:    true,
         }],
      )
      .map_err(|err| format!("no /inrole: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn command_with(_tag: u32, arguments: Vec<Argument>, place: Place) -> Outcome {
      let Some(guild) = place.guild else {
         toast("Use /inrole inside a server");
         return Outcome::None;
      };
      let Some(role) = arguments.iter().find_map(|argument| {
         match argument.value {
            CommandValue::Role(role) => Some(role),
            _ => None,
         }
      }) else {
         toast("Pick a role to look up");
         return Outcome::None;
      };
      let names = match members_with(guild, role).await {
         Ok(names) => names,
         Err(err) => {
            write(Level::Warn, &format!("in-role: {err}"));
            toast("Couldn't look up the members of this role");
            return Outcome::None;
         },
      };
      let note = "Only people Discord has loaded are counted. Scroll the member list to load more.";
      if role == guild {
         return Outcome::Reply(format!("Everyone in the server has @everyone. {note}"));
      }
      toast(&format!("Found {} members with this role", names.len()));
      let text = match names.len() {
         0 => format!("Nobody loaded has <@&{role}> yet. {note}"),
         1 => format!("1 member has <@&{role}>: {}\n{note}", listing(&names)),
         count => format!("{count} members have <@&{role}>: {}\n{note}", listing(&names)),
      };
      Outcome::Reply(text)
   }
}
