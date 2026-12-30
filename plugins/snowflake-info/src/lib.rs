use velacord_sdk::{
   app,
   clock,
   clock::Moment,
   commands,
   commands::{
      Call,
      Field,
      Given,
      Slash,
   },
   names,
   past,
   rest,
   screen,
};

const ONE_DAY: u64 = 86_400_000;
const NEW_ACCOUNT_DAYS: u64 = 30;
struct Parsed {
   id:      u64,
   guild:   Option<u64>,
   channel: Option<u64>,
   hint:    Option<&'static str>,
}

fn digits(text: &str) -> Option<u64> {
   let text = text.trim();
   (!text.is_empty() && text.len() <= 20 && text.chars().all(|digit| digit.is_ascii_digit()))
      .then(|| text.parse().ok())
      .flatten()
}

fn parse(input: &str) -> Option<Parsed> {
   let input = input.trim();
   if let Some(path) = input.split("/channels/").nth(1) {
      let parts: Vec<&str> = path
         .split(['/', '?', '#'])
         .filter(|part| !part.is_empty())
         .collect();
      let guild = parts.first().and_then(|part| digits(part));
      let channel = parts.get(1).and_then(|part| digits(part));
      let message = parts.get(2).and_then(|part| digits(part));
      return match (message, channel) {
         (Some(id), Some(channel)) => {
            Some(Parsed {
               id,
               guild,
               channel: Some(channel),
               hint: Some("message"),
            })
         },
         (None, Some(id)) => {
            Some(Parsed {
               id,
               guild,
               channel: None,
               hint: Some("channel"),
            })
         },
         _ => None,
      };
   }
   let (body, hint) = if let Some(inner) = input.strip_prefix("<@&") {
      (inner, Some("role"))
   } else if let Some(inner) = input
      .strip_prefix("<@!")
      .or_else(|| input.strip_prefix("<@"))
   {
      (inner, Some("user"))
   } else if let Some(inner) = input.strip_prefix("<#") {
      (inner, Some("channel"))
   } else if input.starts_with("<:") || input.starts_with("<a:") {
      (input.rsplit(':').next().unwrap_or(input), Some("emoji"))
   } else {
      (input, None)
   };
   let id = digits(body.trim_end_matches('>'))?;
   Some(Parsed {
      id,
      guild: None,
      channel: None,
      hint,
   })
}

fn local_stamp(at: u64) -> String {
   let moment = Moment::here(at);
   format!("{}, {}", moment.date().long(), moment.seconds())
}

fn plural(count: u64, word: &str) -> String {
   if count == 1 {
      format!("1 {word}")
   } else {
      format!("{count} {word}s")
   }
}

fn age(at: u64) -> String {
   let current = app::clock();
   if at > current {
      return "in the future, so this isn't a real ID yet".to_owned();
   }
   let days = (current - at) / ONE_DAY;
   match days {
      0 => {
         let hours = (current - at) / 3_600_000;
         if hours == 0 {
            "less than an hour ago".to_owned()
         } else {
            format!("{} ago", plural(hours, "hour"))
         }
      },
      1..=60 => format!("{} ago", plural(days, "day")),
      61..=730 => format!("about {} ago", plural(days / 30, "month")),
      _ => {
         let years = days / 365;
         let months = (days % 365) / 30;
         if months == 0 {
            format!("about {} ago", plural(years, "year"))
         } else {
            format!(
               "about {} and {} ago",
               plural(years, "year"),
               plural(months, "month")
            )
         }
      },
   }
}

fn padded(id: u64) -> String {
   format!("{id:020}")
}

async fn cached_user(id: u64) -> Option<(String, bool)> {
   let row = past::find(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), '$.username'), \
       json_extract(CAST(v AS TEXT), '$.bot') FROM users WHERE k = ? LIMIT 1",
      vec![padded(id)],
   )
   .await?;
   let shown = row.text(0);
   let username = row.text(1);
   let bot = matches!(row.text(2).as_deref(), Some("1" | "true"));
   let name = match (shown, username) {
      (Some(shown), Some(username)) if shown != username => format!("{shown} (@{username})"),
      (_, Some(username)) => format!("@{username}"),
      (Some(shown), None) => shown,
      (None, None) => return None,
   };
   Some((name, bot))
}

async fn fetched_user(id: u64) -> Option<(String, bool)> {
   let response = rest::get(format!("/users/{id}")).await.ok()?;
   if response.status != 200 {
      return None;
   }
   let user = response.body.tree()?;
   let username = user.text("username")?;
   let shown = user.text("global_name").filter(|name| !name.is_empty());
   let bot = user.truth("bot").unwrap_or(false);
   let name = match shown {
      Some(shown) if shown != username => format!("{shown} (@{username})"),
      _ => format!("@{username}"),
   };
   Some((name, bot))
}

async fn name_of_channel(id: u64) -> Option<(String, Option<u64>)> {
   let row = past::find(
      "SELECT json_extract(CAST(v AS TEXT), '$.name'), substr(k, 1, 20) FROM channels WHERE k LIKE ? LIMIT 1",
      vec![format!("%:{}", padded(id))],
   )
   .await?;
   let guild = row.number::<u64>(1).filter(|guild| *guild != 0);
   let name = row
      .text(0)
      .map_or_else(|| "a direct message".to_owned(), |name| format!("#{name}"));
   Some((name, guild))
}

async fn cached_message(id: u64) -> Option<(Option<u64>, String)> {
   let query = "SELECT CAST(v AS TEXT) FROM messages WHERE k LIKE ? LIMIT 1";
   let found = past::first(query, vec![format!("%{}", padded(id))]).await;
   let message = found.tree(0)?;
   let written = message.text("content").unwrap_or_default();
   Some((message.id("author/id"), written.chars().take(120).collect()))
}

async fn cached_emoji(id: u64) -> Option<String> {
   let row = past::find(
      "SELECT k FROM guild_emojis WHERE instr(CAST(v AS TEXT), ?) > 0 LIMIT 1",
      vec![id.to_string()],
   )
   .await?;
   let guild = row.number::<u64>(0)?;
   Some(
      names::server(guild)
         .await
         .unwrap_or_else(|| "a server you are in".to_owned()),
   )
}

fn user_line(name: &str, bot: bool, made: u64) -> Vec<String> {
   let mut lines = vec![format!(
      "It is {}: **{name}**",
      if bot { "a bot" } else { "an account" }
   )];
   if !bot && app::clock().saturating_sub(made) < NEW_ACCOUNT_DAYS * ONE_DAY {
      lines.push("Careful: this account is less than a month old.".to_owned());
   }
   lines
}

async fn describe(parsed: &Parsed) -> Vec<String> {
   let id = parsed.id;
   let made = clock::made(id);
   if parsed.hint == Some("message") {
      let mut lines = vec!["It is a message.".to_owned()];
      if let Some(channel) = parsed.channel
         && let Some((name, _)) = name_of_channel(channel).await
      {
         lines.push(format!("Channel: {name}"));
      }
      if let Some(guild) = parsed.guild {
         match names::server(guild).await {
            Some(name) => lines.push(format!("Server: {name}")),
            None => lines.push("Server: one you are not in".to_owned()),
         }
      }
      if let Some((author, content)) = cached_message(id).await {
         if let Some(author) = author
            && let Some((name, _)) = cached_user(author).await
         {
            lines.push(format!("Written by {name}"));
         }
         if !content.is_empty() {
            lines.push(format!("Text: {content}"));
         }
      }
      return lines;
   }
   if parsed.hint != Some("emoji") && parsed.hint != Some("role") {
      if let Some((name, bot)) = cached_user(id).await {
         return user_line(&name, bot, made);
      }
      if let Some(name) = names::server(id).await {
         return vec![format!("It is a server you are in: **{name}**")];
      }
      if let Some((name, guild)) = name_of_channel(id).await {
         let mut line = format!("It is a channel: **{name}**");
         if let Some(guild) = guild
            && let Some(server) = names::server(guild).await
         {
            line.push_str(&format!(" in {server}"));
         }
         return vec![line];
      }
      if let Some((author, content)) = cached_message(id).await {
         let mut lines = vec!["It is a message loaded on this device.".to_owned()];
         if let Some(author) = author
            && let Some((name, _)) = cached_user(author).await
         {
            lines.push(format!("Written by {name}"));
         }
         if !content.is_empty() {
            lines.push(format!("Text: {content}"));
         }
         return lines;
      }
   }
   if let Some(server) = cached_emoji(id).await {
      return vec![format!("It is a custom emoji from {server}")];
   }
   match parsed.hint {
      Some("role") => return vec!["It is a role.".to_owned()],
      Some("emoji") => {
         return vec!["It is a custom emoji from a server you are not in.".to_owned()];
      },
      Some("channel") => return vec!["It is a channel you can't see.".to_owned()],
      _ => {},
   }
   if let Some((name, bot)) = fetched_user(id).await {
      return user_line(&name, bot, made);
   }
   vec![
      "Nothing on this device knows this ID. It may be a message, role or server you can't see."
         .to_owned(),
   ]
}

fn option_text(invocation: &Call, name: &str) -> Option<String> {
   invocation.given.iter().find_map(|argument| {
      match &argument.1 {
         Given::Text(text) if argument.0 == name => Some(text.clone()),
         _ => None,
      }
   })
}

fn shape() -> Vec<Field> {
   vec![
      Field::text("id", "An ID, a mention or a message link")
         .needed()
         .up_to(200),
   ]
}

struct SnowflakeInfo;

#[velacord_sdk::plugin(
   description: "Tells you when any Discord ID, mention or message link was created and what it belongs to with /snowflake, and warns about very new accounts",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for SnowflakeInfo {
   async fn start() -> Result<(), String> {
      Slash::new("snowflake", "Look up when an ID was created and what it is")
         .asks(shape())
         .needed(0u32)?;
      Ok(())
   }

   async fn run(_tag: u32, invocation: Call) -> commands::Answer {
      let typed = option_text(&invocation, "id").unwrap_or_default();
      let Some(parsed) = parse(&typed) else {
         screen::toast("That doesn't look like a Discord ID, mention or message link");
         return commands::Answer::Nothing;
      };
      if parsed.id < (1 << 22) {
         screen::toast("That number is too small to be a Discord ID");
         return commands::Answer::Nothing;
      }
      let made = clock::made(parsed.id);
      let mut lines = vec![
         format!("**ID {}**", parsed.id),
         format!("Created {} ({})", local_stamp(made), age(made)),
      ];
      lines.extend(describe(&parsed).await);
      lines.push(format!(
         "Inside the ID: worker {}, process {}, number {}",
         (parsed.id >> 17) & 0x1F,
         (parsed.id >> 12) & 0x1F,
         parsed.id & 0xFFF
      ));
      commands::Answer::Reply(lines.join("\n"))
   }
}
