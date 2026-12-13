mod clock;
mod kit;
mod names;

use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   host::{
      current_user,
      now,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   navigation::open_channel,
   types::Place,
   ui::{
      ButtonStyle,
      Mounted,
      Node,
      Space,
      TextStyle,
      open_page,
      toast,
   },
};

const PLUGIN: &str = "stranger-dms";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const OPEN_BASE: u32 = 10_000;
const FRIEND: i64 = 1;
const BLOCKED: i64 = 2;
const INCOMING: i64 = 3;
const OUTGOING: i64 = 4;
const AMBER: u32 = 0xFFF0_B232;
const RED: u32 = 0xFFED_4245;
const GREY: u32 = 0xFF94_9BA4;
const NEW_ACCOUNT_DAYS: u64 = 30;
const DAY_MS: u64 = 86_400_000;
const MOST_ROWS: usize = 200;

struct Stranger {
   channel:  u64,
   user:     u64,
   name:     String,
   username: String,
   bot:      bool,
   last:     Option<u64>,
   shared:   usize,
   relation: Option<i64>,
}

thread_local! {
   static SLASH: RefCell<Option<Command>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<(Mounted, Node, Vec<u64>)>> = const { RefCell::new(None) };
}

fn id_of(value: &Value) -> Option<u64> {
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

async fn relations() -> HashMap<u64, i64> {
   names::rows(
      PLUGIN,
      "SELECT json_extract(CAST(v AS TEXT), '$.user_id'), json_extract(CAST(v AS TEXT), '$.type'), k FROM relationships",
      Vec::new(),
   )
   .await
   .iter()
   .filter_map(|row| {
      let user = names::cell_text(row.first())
         .or_else(|| names::cell_text(row.get(2)))?
         .parse()
         .ok()?;
      let kind = names::cell_text(row.get(1))?.parse().ok()?;
      Some((user, kind))
   })
   .collect()
}

async fn shared_servers(user: u64) -> usize {
   names::rows(PLUGIN, "SELECT COUNT(*) FROM members WHERE k LIKE ?", vec![format!("%:{user:020}")])
      .await
      .first()
      .and_then(|row| names::cell_text(row.first()))
      .and_then(|count| count.parse().ok())
      .unwrap_or(0)
}

async fn strangers(me: u64) -> Vec<Stranger> {
   let relations = relations().await;
   let rows = names::rows(
      PLUGIN,
      "SELECT CAST(v AS TEXT) FROM channels WHERE json_extract(CAST(v AS TEXT), '$.type') = 1",
      Vec::new(),
   )
   .await;
   let mut found = Vec::new();
   for row in &rows {
      let Some(channel) = names::cell_text(row.first()).and_then(|text| Value::parse(&text)) else {
         continue;
      };
      let Some(id) = channel.get("id").and_then(|id| id_of(&id)) else {
         continue;
      };
      let user = channel
         .get("recipient_ids")
         .and_then(|ids| ids.items().iter().find_map(id_of))
         .or_else(|| {
            channel
               .get("recipients")
               .and_then(|list| list.items().iter().find_map(|user| user.get("id").and_then(|id| id_of(&id))))
         });
      let Some(user) = user.filter(|user| *user != me) else {
         continue;
      };
      let relation = relations.get(&user).copied();
      if relation == Some(FRIEND) {
         continue;
      }
      let last = channel
         .get("last_message_id")
         .and_then(|id| id_of(&id))
         .map(clock::snowflake_ms);
      found.push((id, user, relation, last));
   }
   found.sort_by(|left, right| right.3.cmp(&left.3));
   found.truncate(MOST_ROWS);
   let mut out = Vec::new();
   for (channel, user, relation, last) in found {
      let profile = names::rows(
         PLUGIN,
         "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), '$.username'), \
          json_extract(CAST(v AS TEXT), '$.bot') FROM users WHERE k = ? LIMIT 1",
         vec![format!("{user:020}")],
      )
      .await;
      let row = profile.first();
      let username = row.and_then(|row| names::cell_text(row.get(1))).unwrap_or_default();
      let name = row
         .and_then(|row| names::cell_text(row.first()))
         .unwrap_or_else(|| if username.is_empty() { "Unknown user".to_owned() } else { username.clone() });
      let bot = row.and_then(|row| names::cell_text(row.get(2))).is_some_and(|bot| bot == "1" || bot == "true");
      out.push(Stranger {
         channel,
         user,
         name,
         username,
         bot,
         last,
         shared: shared_servers(user).await,
         relation,
      });
   }
   out
}

fn build(list: &[Stranger]) -> Option<Node> {
   let root = kit::column(PAGE_ROOT, Space::Md)?;
   let body = kit::scroll()?;
   let column = kit::column(0, Space::Md)?;
   let fresh = list
      .iter()
      .filter(|stranger| now().saturating_sub(clock::snowflake_ms(stranger.user)) < NEW_ACCOUNT_DAYS * DAY_MS)
      .count();
   let no_shared = list.iter().filter(|stranger| stranger.shared == 0 && !stranger.bot).count();
   let stats = kit::row(0, Space::Sm)?;
   kit::add(&stats, kit::stat("Chats with non-friends", &list.len().to_string(), None, None));
   kit::add(&stats, kit::stat("No shared server", &no_shared.to_string(), Some("Among servers loaded here"), None));
   kit::add(&stats, kit::stat("Accounts under 30 days", &fresh.to_string(), None, None));
   column.insert(&stats, None);
   kit::add(
      &column,
      kit::text(
         "Open direct messages with people who aren't your friends. Close the ones you no longer need, so old chats don't stay open to them.",
         TextStyle::Muted,
      ),
   );
   let card = kit::card(Some("Newest first"), None)?;
   for (index, stranger) in list.iter().enumerate() {
      let row = kit::row(0, Space::Sm)?;
      let words = kit::column(0, Space::Xs)?;
      let title = if stranger.username.is_empty() || stranger.username == stranger.name {
         stranger.name.clone()
      } else {
         format!("{} (@{})", stranger.name, stranger.username)
      };
      kit::add(&words, kit::text(&title, TextStyle::Body));
      let mut details = vec![format!("account {}", clock::ago(clock::snowflake_ms(stranger.user)).replace(" ago", " old"))];
      details.push(match stranger.shared {
         0 => "no shared servers".to_owned(),
         count => kit::count(count, "shared server", "shared servers"),
      });
      if let Some(last) = stranger.last {
         details.push(format!("last message {}", clock::ago(last)));
      }
      kit::add(&words, kit::text(&details.join(" · "), TextStyle::Muted));
      row.insert(&words, None);
      if stranger.bot {
         kit::add(&row, kit::badge("App", GREY));
      }
      match stranger.relation {
         Some(BLOCKED) => kit::add(&row, kit::badge("Blocked", RED)),
         Some(INCOMING) => kit::add(&row, kit::badge("Wants to be friends", AMBER)),
         Some(OUTGOING) => kit::add(&row, kit::badge("You sent a request", GREY)),
         _ => {},
      }
      let offset = u32::try_from(index).ok()?;
      kit::add(&row, kit::button(OPEN_BASE + offset, "Open chat", ButtonStyle::Ghost));
      card.insert(&row, None);
   }
   column.insert(&card, None);
   body.insert(&column, None);
   root.insert(&body, None);
   Some(root)
}

async fn show() {
   let Some(me) = current_user() else {
      toast("Discord is still starting. Try again in a moment");
      return;
   };
   let list = strangers(me).await;
   if list.is_empty() {
      toast("All your open direct messages are with friends");
      return;
   }
   PAGE.set(None);
   let Some(root) = build(&list) else {
      toast("The list could not be opened");
      return;
   };
   match open_page("Chats with non-friends", &root) {
      Ok(mounted) => PAGE.set(Some((mounted, root, list.iter().map(|stranger| stranger.channel).collect()))),
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: page: {}", err.name()));
         toast("The list could not be opened");
      },
   }
}

struct StrangerDms;

#[velacord_sdk::plugin(
   grants: [gateway, navigation],
   description: "Adds a /strangerdms command that lists your open direct messages with people who aren't your friends, with account age and shared servers",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for StrangerDms {
   async fn init() -> Result<(), String> {
      let command = register(COMMAND, "strangerdms", "List your chats with people who aren't your friends", None)
         .map_err(|err| format!("no /strangerdms command: {}", err.name()))?;
      SLASH.set(Some(command));
      Ok(())
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      show().await;
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (tag, Event::Press) if tag >= OPEN_BASE => {
            let channel = PAGE.with_borrow(|page| {
               page.as_ref()?.2.get(usize::try_from(tag - OPEN_BASE).ok()?).copied()
            });
            match channel {
               Some(channel) => {
                  if open_channel(None, channel).is_err() {
                     toast("Couldn't open that chat");
                  }
               },
               None => toast("That chat is no longer listed"),
            }
         },
         _ => {},
      }
   }
}
