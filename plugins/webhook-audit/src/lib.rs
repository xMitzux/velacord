mod clock;
mod kit;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   discord::{
      RequestError,
      get,
   },
   host::now,
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      ButtonStyle,
      Choice,
      Component,
      Dialog,
      DialogSize,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Scroll,
      Space,
      TextStyle,
      add_menu_action,
      open_dialog,
      toast,
   },
};

const MENU: u32 = 1;
const ROOT: u32 = 10;
const CLOSE: u32 = 11;
const SHOWN_LIMIT: usize = 150;
const WEEK_MS: u64 = 7 * 86_400_000;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const ORANGE: u32 = 0xF0_B232;
const BLUE: u32 = 0x5B_8DEF;
const GREY: u32 = 0x80_848E;

struct Webhook {
   id:      u64,
   name:    String,
   channel: Option<u64>,
   creator: Option<String>,
   kind:    String,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Mounted>> = const { RefCell::new(None) };
}

fn created_at(id: u64) -> u64 {
   (id >> 22) + DISCORD_EPOCH
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

fn word(value: &Value, key: &str) -> Option<String> {
   value
      .get(key)
      .and_then(|found| found.text())
      .filter(|text| !text.trim().is_empty())
}

async fn server_name(guild: u64) -> String {
   let row = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name') FROM guilds WHERE k = ? LIMIT 1"
         .to_owned(),
      vec![format!("{guild:020}")],
   )
   .await
   .ok()
   .and_then(|rows| rows.rows.into_iter().next())
   .unwrap_or_default();
   cell_text(row.first())
      .or_else(|| cell_text(row.get(1)))
      .unwrap_or_else(|| "this server".to_owned())
}

async fn channel_names(guild: u64) -> HashMap<u64, String> {
   let rows = match sql(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ?".to_owned(),
      vec![format!("{guild:020}:%")],
   )
   .await
   {
      Ok(rows) => rows.rows,
      Err(err) => {
         write(Level::Info, &format!("webhook-audit: channel names: {err}"));
         Vec::new()
      },
   };
   rows
      .iter()
      .filter_map(|row| {
         let key = cell_text(row.first())?;
         let channel = key.split_once(':')?.1.parse::<u64>().ok()?;
         Some((channel, cell_text(row.get(1))?))
      })
      .collect()
}

fn read_webhook(hook: &Value) -> Option<Webhook> {
   let id = hook.get("id").and_then(|id| id.unsigned())?;
   let name = word(hook, "name").unwrap_or_else(|| "Unnamed webhook".to_owned());
   let creator = hook.get("user").and_then(|user| {
      word(&user, "global_name")
         .or_else(|| word(&user, "username"))
         .map(|name| {
            match word(&user, "username") {
               Some(username) if username != name => format!("{name} (@{username})"),
               _ => name,
            }
         })
   });
   let kind = match hook.get("type").and_then(|kind| kind.integer()) {
      Some(2) => {
         let source = hook
            .get("source_channel")
            .and_then(|channel| word(&channel, "name"))
            .map(|name| format!(" #{name}"))
            .unwrap_or_default();
         let place = hook
            .get("source_guild")
            .and_then(|guild| word(&guild, "name"))
            .map(|name| format!(" in {name}"))
            .unwrap_or_default();
         format!("Follows the announcement channel{source}{place}")
      },
      Some(3) => "Made by an app".to_owned(),
      _ => "Incoming webhook".to_owned(),
   };
   Some(Webhook {
      id,
      name,
      channel: hook.get("channel_id").and_then(|id| id.unsigned()),
      creator,
      kind,
   })
}

fn webhook_card(hook: &Webhook, channels: &HashMap<u64, String>) -> Option<Node> {
   let created = created_at(hook.id);
   let fresh = now().saturating_sub(created) < WEEK_MS;
   let card = kit::card(Some(&hook.name), Some(if fresh { ORANGE } else { BLUE }))?;
   let channel = hook
      .channel
      .and_then(|channel| channels.get(&channel))
      .map_or_else(|| "a channel that isn't loaded".to_owned(), |name| format!("#{name}"));
   kit::add(&card, kit::text(&format!("Posts in {channel}"), TextStyle::Body));
   let creator = hook
      .creator
      .as_ref()
      .map_or_else(|| "Created by an unknown person".to_owned(), |name| format!("Created by {name}"));
   kit::add(&card, kit::text(&creator, TextStyle::Body));
   kit::add(
      &card,
      kit::text(
         &format!("Created {} \u{b7} {}", clock::date(created), clock::ago(created)),
         TextStyle::Muted,
      ),
   );
   let badges = kit::row(0, Space::Xs)?;
   if fresh {
      kit::add(&badges, kit::badge("New", ORANGE));
   }
   kit::add(&badges, kit::badge(&hook.kind, GREY));
   card.insert(&badges, None);
   Some(card)
}

fn build(server: &str, hooks: &[Webhook], channels: &HashMap<u64, String>) -> Option<(Node, Node)> {
   let root = kit::column(ROOT, Space::Md)?;
   let tiles = kit::row(0, Space::Sm)?;
   let this_week = hooks
      .iter()
      .filter(|hook| now().saturating_sub(created_at(hook.id)) < WEEK_MS)
      .count();
   let with_hooks = hooks.iter().filter_map(|hook| hook.channel).collect::<HashSet<_>>().len();
   kit::add(&tiles, kit::stat("Webhooks", &hooks.len().to_string(), Some("can post as anyone they like"), Some(VIOLET)));
   kit::add(&tiles, kit::stat("Created this week", &this_week.to_string(), Some("in the last 7 days"), Some(ORANGE)));
   kit::add(&tiles, kit::stat("Channels with webhooks", &with_hooks.to_string(), None, Some(GREEN)));
   root.insert(&tiles, None);
   let scroll = Node::create(
      0,
      &Component::Scroll(Scroll {
         max_height: Some(460),
         columns:    1,
      }),
   )
   .ok()?;
   let list = kit::column(0, Space::Sm)?;
   if hooks.is_empty() {
      kit::add(&list, kit::text(&format!("{server} has no webhooks."), TextStyle::Muted));
   }
   for hook in hooks.iter().take(SHOWN_LIMIT) {
      kit::add(&list, webhook_card(hook, channels));
   }
   if hooks.len() > SHOWN_LIMIT {
      kit::add(
         &list,
         kit::text(&format!("And {} older ones.", hooks.len() - SHOWN_LIMIT), TextStyle::Muted),
      );
   }
   scroll.insert(&list, None);
   root.insert(&scroll, None);
   let footer = kit::row(0, Space::Sm)?;
   kit::add(&footer, kit::button(CLOSE, "Close", ButtonStyle::Primary));
   Some((root, footer))
}

async fn open(guild: u64) {
   toast("Loading webhooks");
   let response = match get(format!("/guilds/{guild}/webhooks")).await {
      Ok(response) => response,
      Err(err) => {
         write(Level::Warn, &format!("webhook-audit: {}", err.name()));
         toast(match err {
            RequestError::NoSessionYet => "Discord is still starting. Try again in a moment",
            _ => "Couldn't load the webhooks. Try again in a moment",
         });
         return;
      },
   };
   match response.status {
      200 => {},
      403 => {
         toast("You need the Manage Webhooks permission to see this server's webhooks");
         return;
      },
      429 => {
         toast("Discord asked to slow down. Try again in a few seconds");
         return;
      },
      other => {
         write(Level::Warn, &format!("webhook-audit: HTTP {other}"));
         toast("Couldn't load the webhooks. Try again in a moment");
         return;
      },
   }
   let Some(list) = Value::parse(&response.body) else {
      toast("Couldn't read the webhooks");
      return;
   };
   let mut hooks = list.items().iter().filter_map(read_webhook).collect::<Vec<_>>();
   hooks.sort_by(|left, right| right.id.cmp(&left.id));
   let server = server_name(guild).await;
   let channels = channel_names(guild).await;
   let Some((root, footer)) = build(&server, &hooks, &channels) else {
      toast("Couldn't open the webhook list");
      return;
   };
   let subtitle = match hooks.len() {
      0 => "No webhooks".to_owned(),
      1 => "1 webhook".to_owned(),
      count => format!("{count} webhooks, newest first"),
   };
   SHOWN.set(None);
   match open_dialog(
      &Dialog {
         title:    format!("Webhooks in {server}"),
         subtitle: Some(subtitle),
         size:     DialogSize::Large,
      },
      &root,
      Some(&footer),
   ) {
      Ok(mounted) => SHOWN.set(Some(mounted)),
      Err(err) => {
         write(Level::Warn, &format!("webhook-audit: dialog: {}", err.name()));
         toast("Couldn't open the webhook list");
      },
   }
}

struct WebhookAudit;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read],
   description: "Adds a Webhooks row to the server menu that shows every webhook, who made it and when",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for WebhookAudit {
   async fn init() -> Result<(), String> {
      let action = add_menu_action(MENU, MenuTarget::Guild, &MenuAction {
         row:         Choice {
            label:  "Webhooks".to_owned(),
            icon:   Some(Icon::Mana("Webhook".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      open(id).await;
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if matches!((tag, &event), (CLOSE, Event::Press) | (_, Event::Dismissed)) {
         SHOWN.set(None);
      }
   }
}
