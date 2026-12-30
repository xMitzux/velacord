use velacord_sdk::{
   Hold,
   Spot,
   app,
   build,
   commands,
   commands::{
      Call,
      Slash,
   },
   events,
   events::{
      Heard,
      Only,
   },
   names,
   options,
   options::OptionRow,
   page,
   past,
   screen,
   screen::Note,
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

const HOOK_READY: u32 = 1;
const ON_START: u32 = 2;
const COMMAND: u32 = 3;
const PAGE_ROOT: u32 = 10;
const RELOAD: u32 = 11;
const ROWS: u32 = 1000;
const WAIT_STEP_MS: u32 = 2000;
const WAIT_STEPS: u32 = 20;
const CALM_DOWN: u32 = 8000;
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
   shown: Vec<(u64, Option<u64>)>,
}

velacord_sdk::memory! {
   STATE: State;
   READY: Cell<bool>;
   DONE: Cell<bool>;
}

async fn chat_label(channel: u64, info: &names::Channel) -> String {
   match info.kind {
      Some(names::DM) => {
         let row = past::first("SELECT json_extract(CAST(v AS TEXT), '$.recipient_ids[0]'), \
             json_extract(CAST(v AS TEXT), '$.recipients[0].id') FROM channels WHERE k LIKE ? LIMIT 1", vec![format!("%:{channel:020}")])
         .await;
         let partner = row
            .text(0)
            .or_else(|| row.text(1))
            .and_then(|id| id.parse::<u64>().ok())
            .filter(|id| Some(*id) != app::me());
         match partner {
            Some(partner) => format!("DM with {}", names::person(partner).await),
            None => "A direct message".to_owned(),
         }
      },
      Some(names::GROUP_CHAT) => {
         info
            .name
            .clone()
            .unwrap_or_else(|| "A group chat".to_owned())
      },
      _ => names::place(channel, info.guild).await,
   }
}

async fn unread() -> Vec<Unread> {
   let rows = past::rows(
      "SELECT k, CAST(v AS TEXT) FROM read_states \
       WHERE json_extract(CAST(v AS TEXT), '$.mention_count') > 0",
      Vec::new(),
   )
   .await;
   let mut found = Vec::new();
   for row in rows {
      let Some(channel) = row
         .text(0)
         .and_then(|key| key.rsplit(':').next()?.parse::<u64>().ok())
      else {
         continue;
      };
      let Some(state) = row.tree(1) else {
         continue;
      };
      let mentions = state.id("mention_count").unwrap_or(0);
      if mentions == 0 {
         continue;
      }
      let info = names::channel(channel).await;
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
   screen::notify(&Note::new(
      &format!(
         "While you were away: {} in {}",
         wording::count(total, "unread mention", "unread mentions"),
         wording::count(list.len() as u64, "chat", "chats")
      ),
      &format!("{}. Use /unread to go through them.", parts.join(", ")),
   ));
}

async fn build() -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let list = unread().await;
   let total = list.iter().map(|unread| unread.mentions).sum::<u64>();
   let tiles = build::row(0, Gap::Small)?;
   build::add(
      &tiles,
      build::stat("Unread mentions", &total.to_string(), None, Some(VIOLET)),
   );
   build::add(
      &tiles,
      build::stat("Chats", &list.len().to_string(), None, Some(BLUE)),
   );
   column.put(&tiles, None);
   build::add(&column, build::button(RELOAD, "Refresh", ButtonLook::Bare));
   if list.is_empty() {
      build::add(
         &column,
         build::text(
            "No unread mentions. You are all caught up.",
            Lettering::Quiet,
         ),
      );
   }
   let mut shown = Vec::new();
   for (index, unread) in (0u32..).zip(list.iter().take(SHOWN)) {
      let line = build::row(0, Gap::Small)?;
      build::add(
         &line,
         build::text(
            &format!(
               "{} \u{b7} {}",
               unread.label,
               wording::count(unread.mentions, "mention", "mentions")
            ),
            Lettering::Normal,
         ),
      );
      build::add(&line, build::button(ROWS + index, "Open", ButtonLook::Bare));
      column.put(&line, None);
      shown.push((unread.channel, unread.guild));
   }
   STATE.with_borrow_mut(|state| state.shown = shown);
   build::add(
      &column,
      build::text(
         "Counts come from Discord's own unread markers, the same ones behind the red badges.",
         Lettering::Quiet,
      ),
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
   description: "When Discord starts, tells you how many mentions you missed and where, and lists them with /unread so you can go through them one by one",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StartupDigest {
   async fn start() -> Result<(), String> {
      options::show(&[OptionRow::button([
         "open",
         "Show unread mentions",
         "Lists every chat with unread mentions",
      ])]);
      let all = Only::ALL;
      events::listen(HOOK_READY, "READY", all).offer("READY is not followed");
      Slash::new("unread", "See where you have unread mentions").offer(COMMAND);
      app::later(ON_START, 0);
      Ok(())
   }

   async fn heard(_tag: u32, _payload: &Heard) {
      READY.set(true);
   }

   async fn later(tag: u32, _id: u64) {
      if tag == ON_START {
         for _ in 0..WAIT_STEPS {
            if READY.get() {
               break;
            }
            app::sleep(WAIT_STEP_MS).await;
         }
         if !READY.get() {
            return;
         }
         app::sleep(CALM_DOWN).await;
         digest().await;
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open().await;
      commands::Answer::Nothing
   }

   async fn pressed(key: String) {
      if key == "open" {
         open().await;
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => page::close(),
         (RELOAD, Touch::Pressed) => {
            page::fill(build().await);
            screen::toast("Updated");
         },
         (tag, Touch::Pressed) if tag >= ROWS => {
            let picked = STATE.with_borrow(|state| state.shown.get((tag - ROWS) as usize).copied());
            if let Some((channel, guild)) = picked
               && travel::to_channel(guild, channel).is_err()
            {
               screen::toast("Couldn't open that chat");
            }
         },
         _ => {},
      }
   }
}
