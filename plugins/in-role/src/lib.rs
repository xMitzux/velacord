use velacord_sdk::{
   Tree,
   app,
   commands,
   commands::{
      Call,
      Field,
      Slash,
      Takes,
   },
   data::Kind,
   past,
   screen,
};

const MOST_LETTERS: usize = 1700;

fn has_role(member: &Tree, role: u64) -> bool {
   member
      .at("roles")
      .filter(|roles| roles.sort() == Kind::List)
      .is_some_and(|roles| {
         roles.items().iter().any(|item| {
            item
               .as_text()
               .and_then(|id| id.parse::<u64>().ok())
               .or_else(|| item.as_id())
               == Some(role)
         })
      })
}

async fn members_with(guild: u64, role: u64) -> Result<Vec<String>, String> {
   let rows = past::ask(
      "SELECT m.k, CAST(m.v AS TEXT), json_extract(CAST(u.v AS TEXT), '$.global_name'), \
       json_extract(CAST(u.v AS TEXT), '$.username') FROM members m LEFT JOIN users u ON u.k = \
       substr(m.k, 22) WHERE m.k LIKE ?"
         .to_owned(),
      vec![format!("{guild:020}:%")],
   )
   .await?;
   let mut names = Vec::new();
   for row in &rows.rows {
      let Some(member) = row.tree(1) else {
         continue;
      };
      if !has_role(&member, role) {
         continue;
      }
      let user = row.text(0).and_then(|key| {
         key.split_once(':')
            .and_then(|(_, user)| user.parse::<u64>().ok())
      });
      let nick = member.text("nick").filter(|nick| !nick.is_empty());
      let name = nick
         .or_else(|| row.text(2))
         .or_else(|| row.text(3))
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
      let piece = if out.is_empty() {
         name.clone()
      } else {
         format!(", {name}")
      };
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
   description: "Lists who has a role in a server with /inrole",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for InRole {
   async fn start() -> Result<(), String> {
      Slash::new("inrole", "Lists the members who have a role")
         .asks([Field::new(Takes::Role, "role", "The role to look up").needed()])
         .needed(0u32)?;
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
         screen::toast("Use /inrole inside a server");
         return commands::Answer::Nothing;
      };
      let Some(role) = arguments.iter().find_map(|argument| {
         match argument.1 {
            commands::Given::Role(role) => Some(role),
            _ => None,
         }
      }) else {
         screen::toast("Pick a role to look up");
         return commands::Answer::Nothing;
      };
      let names = match members_with(guild, role).await {
         Ok(names) => names,
         Err(err) => {
            app::warn(&format!("in-role: {err}"));
            screen::toast("Couldn't look up the members of this role");
            return commands::Answer::Nothing;
         },
      };
      let note = "Only people Discord has loaded are counted. Scroll the member list to load more.";
      if role == guild {
         return commands::Answer::Reply(format!("Everyone in the server has @everyone. {note}"));
      }
      screen::toast(&format!("Found {} members with this role", names.len()));
      let text = match names.len() {
         0 => format!("Nobody loaded has <@&{role}> yet. {note}"),
         1 => format!("1 member has <@&{role}>: {}\n{note}", listing(&names)),
         count => {
            format!(
               "{count} members have <@&{role}>: {}\n{note}",
               listing(&names)
            )
         },
      };
      commands::Answer::Reply(text)
   }
}
