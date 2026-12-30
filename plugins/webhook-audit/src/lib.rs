use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   Spot,
   Tree,
   Trouble,
   app,
   build,
   clock,
   menus,
   menus::{
      On,
      Row,
   },
   names,
   past,
   rest,
   screen,
   screen::{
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
const SHOWN_LIMIT: usize = 150;
const WEEK_MS: u64 = 7 * 86_400_000;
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

velacord_sdk::memory! {
   SHOWN: Option<Shown>;
}

async fn channel_names(guild: u64) -> HashMap<u64, String> {
   let rows = match past::ask(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ?".to_owned(),
      vec![format!("{guild:020}:%")],
   )
   .await
   {
      Ok(rows) => rows.rows,
      Err(err) => {
         app::note(&format!("webhook-audit: channel names: {err}"));
         Vec::new()
      },
   };
   rows
      .iter()
      .filter_map(|row| {
         let key = row.text(0)?;
         let channel = key.split_once(':')?.1.parse::<u64>().ok()?;
         Some((channel, row.text(1)?))
      })
      .collect()
}

fn read_webhook(hook: &Tree) -> Option<Webhook> {
   let id = hook.id("id")?;
   let name = hook
      .word("name")
      .unwrap_or_else(|| "Unnamed webhook".to_owned());
   let creator = hook.at("user").and_then(|user| {
      user
         .word("global_name")
         .or_else(|| user.word("username"))
         .map(|name| {
            match user.word("username") {
               Some(username) if username != name => format!("{name} (@{username})"),
               _ => name,
            }
         })
   });
   let kind = match hook.whole("type") {
      Some(2) => {
         let source = hook
            .word("source_channel/name")
            .map(|name| format!(" #{name}"))
            .unwrap_or_default();
         let place = hook
            .word("source_guild/name")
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
      channel: hook.channel(),
      creator,
      kind,
   })
}

fn webhook_card(hook: &Webhook, channels: &HashMap<u64, String>) -> Option<Node> {
   let created = clock::made(hook.id);
   let fresh = app::clock().saturating_sub(created) < WEEK_MS;
   let card = build::card(Some(&hook.name), Some(if fresh { ORANGE } else { BLUE }))?;
   let channel = hook
      .channel
      .and_then(|channel| channels.get(&channel))
      .map_or_else(
         || "a channel that isn't loaded".to_owned(),
         |name| format!("#{name}"),
      );
   build::add(
      &card,
      build::text(&format!("Posts in {channel}"), Lettering::Normal),
   );
   let creator = hook.creator.as_ref().map_or_else(
      || "Created by an unknown person".to_owned(),
      |name| format!("Created by {name}"),
   );
   build::add(&card, build::text(&creator, Lettering::Normal));
   build::add(
      &card,
      build::text(
         &format!(
            "Created {} \u{b7} {}",
            clock::short_date(created),
            clock::short_ago(created)
         ),
         Lettering::Quiet,
      ),
   );
   let badges = build::row(0, Gap::Tiny)?;
   if fresh {
      build::add(&badges, build::badge("New", ORANGE));
   }
   build::add(&badges, build::badge(&hook.kind, GREY));
   card.put(&badges, None);
   Some(card)
}

fn build(server: &str, hooks: &[Webhook], channels: &HashMap<u64, String>) -> Option<(Node, Node)> {
   let root = build::column(ROOT, Gap::Medium)?;
   let tiles = build::row(0, Gap::Small)?;
   let this_week = hooks
      .iter()
      .filter(|hook| app::clock().saturating_sub(clock::made(hook.id)) < WEEK_MS)
      .count();
   let with_hooks = hooks
      .iter()
      .filter_map(|hook| hook.channel)
      .collect::<HashSet<_>>()
      .len();
   build::add(
      &tiles,
      build::stat(
         "Webhooks",
         &hooks.len().to_string(),
         Some("can post as anyone they like"),
         Some(VIOLET),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Created this week",
         &this_week.to_string(),
         Some("in the last 7 days"),
         Some(ORANGE),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "These channels have webhooks",
         &with_hooks.to_string(),
         None,
         Some(GREEN),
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
   if hooks.is_empty() {
      build::add(
         &list,
         build::text(&format!("{server} has no webhooks."), Lettering::Quiet),
      );
   }
   for hook in hooks.iter().take(SHOWN_LIMIT) {
      build::add(&list, webhook_card(hook, channels));
   }
   if hooks.len() > SHOWN_LIMIT {
      build::add(
         &list,
         build::text(
            &format!("And {} older ones.", hooks.len() - SHOWN_LIMIT),
            Lettering::Quiet,
         ),
      );
   }
   scroll.put(&list, None);
   root.put(&scroll, None);
   let footer = build::row(0, Gap::Small)?;
   build::add(&footer, build::button(CLOSE, "Close", ButtonLook::Main));
   Some((root, footer))
}

async fn open(guild: u64) {
   screen::toast("Loading webhooks");
   let response = match rest::get(format!("/guilds/{guild}/webhooks")).await {
      Ok(response) => response,
      Err(err) => {
         app::warn(&format!("webhook-audit: {}", err.name()));
         screen::toast(match err {
            Trouble::NotReady => "Discord is still starting. Try again in a moment",
            _ => "Couldn't load the webhooks. Try again in a moment",
         });
         return;
      },
   };
   match response.status {
      200 => {},
      403 => {
         screen::toast("You need the Manage Webhooks permission to see this server's webhooks");
         return;
      },
      429 => {
         screen::toast("Discord asked to slow down. Try again in a few seconds");
         return;
      },
      other => {
         app::warn(&format!("webhook-audit: HTTP {other}"));
         screen::toast("Couldn't load the webhooks. Try again in a moment");
         return;
      },
   }
   let Some(list) = response.body.tree() else {
      screen::toast("Couldn't read the webhooks");
      return;
   };
   let mut hooks = list
      .items()
      .iter()
      .filter_map(read_webhook)
      .collect::<Vec<_>>();
   hooks.sort_by(|left, right| right.id.cmp(&left.id));
   let server = names::server(guild)
      .await
      .unwrap_or_else(|| "this server".to_owned());
   let channels = channel_names(guild).await;
   let Some((root, footer)) = build(&server, &hooks, &channels) else {
      screen::toast("Couldn't open the webhook list");
      return;
   };
   let subtitle = match hooks.len() {
      0 => "No webhooks".to_owned(),
      1 => "1 webhook".to_owned(),
      count => format!("{count} webhooks, newest first"),
   };
   SHOWN.set(None);
   match screen::open_dialog(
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
         app::warn(&format!("webhook-audit: dialog: {}", err.name()));
         screen::toast("Couldn't open the webhook list");
      },
   }
}

struct WebhookAudit;

#[velacord_sdk::plugin(
   description: "Adds a Webhooks row to the server menu that shows every webhook, who made it and when",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for WebhookAudit {
   async fn start() -> Result<(), String> {
      menus::keep(MENU, On::Guild, Row::new("Webhooks", "Webhook"))?;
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
