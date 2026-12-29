mod clock;
mod names;
use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Spot,
   Tree,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   screen::{
      self,
      Shown,
   },
   travel,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
   wording,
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
   static PAGE: RefCell<Option<(Shown, Node, Vec<u64>)>> = const { RefCell::new(None) };
}

fn id_of(value: &Tree) -> Option<u64> {
   value.as_id().or_else(|| value.as_text()?.parse().ok())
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
   names::rows(PLUGIN, "SELECT COUNT(*) FROM members WHERE k LIKE ?", vec![
      format!("%:{user:020}"),
   ])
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
      let Some(channel) = names::cell_text(row.first()).and_then(|text| Tree::parse(&text)) else {
         continue;
      };
      let Some(id) = channel.at("id").and_then(|id| id_of(&id)) else {
         continue;
      };
      let user = channel
         .at("recipient_ids")
         .and_then(|ids| ids.items().iter().find_map(id_of))
         .or_else(|| {
            channel.at("recipients").and_then(|list| {
               list
                  .items()
                  .iter()
                  .find_map(|user| user.at("id").and_then(|id| id_of(&id)))
            })
         });
      let Some(user) = user.filter(|user| *user != me) else {
         continue;
      };
      let relation = relations.get(&user).copied();
      if relation == Some(FRIEND) {
         continue;
      }
      let last = channel
         .at("last_message_id")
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
      let username = row
         .and_then(|row| names::cell_text(row.get(1)))
         .unwrap_or_default();
      let name = row
         .and_then(|row| names::cell_text(row.first()))
         .unwrap_or_else(|| {
            if username.is_empty() {
               "Unknown user".to_owned()
            } else {
               username.clone()
            }
         });
      let bot = row
         .and_then(|row| names::cell_text(row.get(2)))
         .is_some_and(|bot| bot == "1" || bot == "true");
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
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   let fresh = list
      .iter()
      .filter(|stranger| {
         app::clock().saturating_sub(clock::snowflake_ms(stranger.user)) < NEW_ACCOUNT_DAYS * DAY_MS
      })
      .count();
   let no_shared = list
      .iter()
      .filter(|stranger| stranger.shared == 0 && !stranger.bot)
      .count();
   let stats = build::row(0, Gap::Small)?;
   build::add(
      &stats,
      build::stat(
         "Chats with non-friends",
         &list.len().to_string(),
         None,
         None,
      ),
   );
   build::add(
      &stats,
      build::stat(
         "No shared server",
         &no_shared.to_string(),
         Some("Among servers loaded here"),
         None,
      ),
   );
   build::add(
      &stats,
      build::stat("Accounts under 30 days", &fresh.to_string(), None, None),
   );
   column.put(&stats, None);
   build::add(
      &column,
      build::text(
         "Open direct messages with people who aren't your friends. Close the ones you no longer need, so old chats don't stay open to them.",
         Lettering::Quiet,
      ),
   );
   let card = build::card(Some("Newest first"), None)?;
   for (index, stranger) in list.iter().enumerate() {
      let row = build::row(0, Gap::Small)?;
      let words = build::column(0, Gap::Tiny)?;
      let title = if stranger.username.is_empty() || stranger.username == stranger.name {
         stranger.name.clone()
      } else {
         format!("{} (@{})", stranger.name, stranger.username)
      };
      build::add(&words, build::text(&title, Lettering::Normal));
      let mut details = vec![format!(
         "account {}",
         clock::ago(clock::snowflake_ms(stranger.user)).replace(" ago", " old")
      )];
      details.push(match stranger.shared {
         0 => "no shared servers".to_owned(),
         count => wording::count(count, "shared server", "shared servers"),
      });
      if let Some(last) = stranger.last {
         details.push(format!("last message {}", clock::ago(last)));
      }
      build::add(&words, build::text(&details.join(" · "), Lettering::Quiet));
      row.put(&words, None);
      if stranger.bot {
         build::add(&row, build::badge("App", GREY));
      }
      match stranger.relation {
         Some(BLOCKED) => build::add(&row, build::badge("Blocked", RED)),
         Some(INCOMING) => build::add(&row, build::badge("Wants to be friends", AMBER)),
         Some(OUTGOING) => build::add(&row, build::badge("You sent a request", GREY)),
         _ => {},
      }
      let offset = u32::try_from(index).ok()?;
      build::add(
         &row,
         build::button(OPEN_BASE + offset, "Open chat", ButtonLook::Bare),
      );
      card.put(&row, None);
   }
   column.put(&card, None);
   body.put(&column, None);
   root.put(&body, None);
   Some(root)
}

async fn show() {
   let Some(me) = app::me() else {
      screen::toast("Discord is still starting. Try again in a moment");
      return;
   };
   let list = strangers(me).await;
   if list.is_empty() {
      screen::toast("All your open direct messages are with friends");
      return;
   }
   PAGE.set(None);
   let Some(root) = build(&list) else {
      screen::toast("The list could not be opened");
      return;
   };
   match screen::open_page("Chats with non-friends", &root) {
      Ok(mounted) => {
         PAGE.set(Some((
            mounted,
            root,
            list.iter().map(|stranger| stranger.channel).collect(),
         )))
      },
      Err(err) => {
         app::warn(&format!("{PLUGIN}: page: {}", err.name()));
         screen::toast("The list could not be opened");
      },
   }
}

struct StrangerDms;

#[velacord_sdk::plugin(
   description: "Adds a /strangerdms command that lists your open direct messages with people who aren't your friends, with account age and shared servers",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for StrangerDms {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         COMMAND,
         "strangerdms",
         "List your chats with people who aren't your friends",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /strangerdms command: {}", err.name()))?;
      SLASH.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      show().await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (tag, Touch::Pressed) if tag >= OPEN_BASE => {
            let channel = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .2
                  .get(usize::try_from(tag - OPEN_BASE).ok()?)
                  .copied()
            });
            match channel {
               Some(channel) => {
                  if travel::to_channel(None, channel).is_err() {
                     screen::toast("Couldn't open that chat");
                  }
               },
               None => screen::toast("That chat is no longer listed"),
            }
         },
         _ => {},
      }
   }
}
