mod cache;
mod clock;
mod kit;
mod opts;
mod page;

use std::cell::{
   Cell as Flag,
   RefCell,
};

use exports::velacord::plugin::{
   commands_handler::Outcome,
   ui_handler::Event,
};
use velacord::plugin::{
   commands::{
      Command,
      register,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   navigation::open_channel,
   settings::define,
   types::Place,
   ui::{
      ButtonStyle,
      Node,
      Space,
      TextStyle,
      notify,
      toast,
   },
};

const HOOK_READY: u32 = 1;
const HOOK_START: u32 = 2;
const COMMAND: u32 = 3;
const PAGE_ROOT: u32 = 10;
const RELOAD: u32 = 11;
const ROWS: u32 = 1000;
const WAIT_STEP_MS: u32 = 2000;
const WAIT_STEPS: u32 = 20;
const SETTLE_MS: u32 = 8000;
const NAMED: usize = 4;
const SHOWN: usize = 60;
const VIOLET: u32 = 0x7C_5CF6;
const BLUE: u32 = 0x5B_8DEF;

#[derive(Clone)]
struct Unread {
   channel:  u64,
   guild:    Option<u64>,
   label:    String,
   mentions: u64,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Subscription>,
   command: Option<Command>,
   shown:   Vec<(u64, Option<u64>)>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static READY: Flag<bool> = const { Flag::new(false) };
   static DONE: Flag<bool> = const { Flag::new(false) };
}

async fn chat_label(channel: u64, info: &cache::ChannelInfo) -> String {
   match info.kind {
      Some(cache::DM) => {
         let row = cache::first_row(
            "SELECT json_extract(CAST(v AS TEXT), '$.recipient_ids[0]'), \
             json_extract(CAST(v AS TEXT), '$.recipients[0].id') FROM channels WHERE k LIKE ? LIMIT 1",
            vec![format!("%:{channel:020}")],
         )
         .await;
         let partner = cache::cell_text(row.first())
            .or_else(|| cache::cell_text(row.get(1)))
            .and_then(|id| id.parse::<u64>().ok())
            .filter(|id| Some(*id) != current_user());
         match partner {
            Some(partner) => format!("DM with {}", cache::user_name(partner).await),
            None => "A direct message".to_owned(),
         }
      },
      Some(cache::GROUP_DM) => info.name.clone().unwrap_or_else(|| "A group chat".to_owned()),
      _ => cache::place_label(channel, info.guild).await,
   }
}

async fn unread() -> Vec<Unread> {
   let rows = cache::rows(
      "SELECT k, CAST(v AS TEXT) FROM read_states \
       WHERE json_extract(CAST(v AS TEXT), '$.mention_count') > 0",
      Vec::new(),
   )
   .await;
   let mut found = Vec::new();
   for row in rows {
      let Some(channel) = cache::cell_text(row.first()).and_then(|key| key.rsplit(':').next()?.parse::<u64>().ok()) else {
         continue;
      };
      let Some(state) = cache::cell_text(row.get(1)).and_then(|text| Value::parse(&text)) else {
         continue;
      };
      let mentions = state.get("mention_count").and_then(|count| count.unsigned()).unwrap_or(0);
      if mentions == 0 {
         continue;
      }
      let info = cache::channel_info(channel).await;
      if info.kind.is_none() {
         continue;
      }
      let label = chat_label(channel, &info).await;
      found.push(Unread {
         channel,
         guild: info.guild,
         label,
         mentions,
      });
   }
   found.sort_by_key(|unread| std::cmp::Reverse(unread.mentions));
   found
}

async fn digest() {
   if DONE.replace(true) {
      return;
   }
   let list = unread().await;
   if list.is_empty() {
      return;
   }
   let total = list.iter().map(|unread| unread.mentions).sum::<u64>();
   let mut parts = list
      .iter()
      .take(NAMED)
      .map(|unread| format!("{} ({})", unread.label, unread.mentions))
      .collect::<Vec<_>>();
   if list.len() > NAMED {
      parts.push(format!("{} more", list.len() - NAMED));
   }
   notify(
      &format!(
         "While you were away: {} in {}",
         cache::plural(total, "unread mention", "unread mentions"),
         cache::plural(list.len() as u64, "chat", "chats")
      ),
      Some(&format!("{}. Use /unread to go through them.", parts.join(", "))),
      false,
   );
}

async fn build() -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let list = unread().await;
   let total = list.iter().map(|unread| unread.mentions).sum::<u64>();
   let tiles = kit::row(0, Space::Sm)?;
   kit::add(&tiles, kit::stat("Unread mentions", &total.to_string(), None, Some(VIOLET)));
   kit::add(&tiles, kit::stat("Chats", &list.len().to_string(), None, Some(BLUE)));
   column.insert(&tiles, None);
   kit::add(&column, kit::button(RELOAD, "Refresh", ButtonStyle::Ghost));
   if list.is_empty() {
      kit::add(&column, kit::text("No unread mentions. You are all caught up.", TextStyle::Muted));
   }
   let mut shown = Vec::new();
   for (index, unread) in (0u32..).zip(list.iter().take(SHOWN)) {
      let line = kit::row(0, Space::Sm)?;
      kit::add(
         &line,
         kit::text(
            &format!("{} \u{b7} {}", unread.label, cache::plural(unread.mentions, "mention", "mentions")),
            TextStyle::Body,
         ),
      );
      kit::add(&line, kit::button(ROWS + index, "Open", ButtonStyle::Ghost));
      column.insert(&line, None);
      shown.push((unread.channel, unread.guild));
   }
   STATE.with_borrow_mut(|state| state.shown = shown);
   kit::add(
      &column,
      kit::text("Counts come from Discord's own unread markers, the same ones behind the red badges.", TextStyle::Muted),
   );
   Some(column)
}

async fn open() {
   if page::open("Unread mentions", PAGE_ROOT) {
      page::fill(build().await);
   }
}

struct StartupDigest;

#[velacord_sdk::plugin(
   grants: [gateway, navigation],
   description: "When Discord starts, tells you how many mentions you missed and where, and lists them with /unread so you can go through them one by one",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StartupDigest {
   async fn init() -> Result<(), String> {
      define(&[opts::button("open", "Show unread mentions", "Lists every chat with unread mentions")]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      match subscribe(HOOK_READY, "READY", all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => write(Level::Info, &format!("READY is not followed: {err:?}")),
      }
      let command = register(COMMAND, "unread", "See where you have unread mentions", None)
         .inspect_err(|err| write(Level::Info, &format!("no /unread: {err:?}")))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
      });
      defer(HOOK_START, 0);
      Ok(())
   }

   async fn gateway_event(_tag: u32, _payload: &Payload) {
      READY.set(true);
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == HOOK_START {
         for _ in 0..WAIT_STEPS {
            if READY.get() {
               break;
            }
            sleep(WAIT_STEP_MS).await;
         }
         if !READY.get() {
            return;
         }
         sleep(SETTLE_MS).await;
         digest().await;
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open().await;
      Outcome::None
   }

   async fn setting_pressed(key: String) {
      if key == "open" {
         open().await;
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => page::close(),
         (RELOAD, Event::Press) => {
            page::fill(build().await);
            toast("Updated");
         },
         (tag, Event::Press) if tag >= ROWS => {
            let picked = STATE.with_borrow(|state| state.shown.get((tag - ROWS) as usize).copied());
            if let Some((channel, guild)) = picked
               && open_channel(guild, channel).is_err()
            {
               toast("Couldn't open that chat");
            }
         },
         _ => {},
      }
   }
}
