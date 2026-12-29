mod cache;
mod clock;
mod opts;
mod page;
mod presence;
mod voice;
use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   options,
   screen,
   travel,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

const HOOK_EVENTS: u32 = 1;
const COMMAND: u32 = 2;
const PAGE_ROOT: u32 = 10;
const RELOAD: u32 = 11;
const ROWS: u32 = 1000;
const GREEN: u32 = 0x57_F287;
const AMBER: u32 = 0xF0_B232;

#[derive(Default)]
struct State {
   hooks:   Vec<Listener>,
   command: Option<Command>,
   shown:   Vec<u64>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn busy_reason(user: u64, presence: &presence::Presence) -> Option<String> {
   if presence.status == "dnd" {
      return Some("do not disturb".to_owned());
   }
   if let Some(game) = presence.game() {
      return Some(format!("playing {}", game.name));
   }
   if presence
      .acts
      .iter()
      .any(|act| act.kind == presence::STREAMING)
   {
      return Some("streaming".to_owned());
   }
   if voice::of(user).is_some() {
      return Some("in voice".to_owned());
   }
   if presence.status == "idle" {
      return Some("away".to_owned());
   }
   None
}

async fn build() -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let mut free = Vec::new();
   let mut busy = Vec::new();
   for (user, presence) in presence::everyone() {
      if !presence::is_friend(user) || !presence.online() {
         continue;
      }
      let name = cache::user_name(user).await;
      match busy_reason(user, &presence) {
         None => free.push((name, user, presence)),
         Some(reason) => busy.push((name, reason)),
      }
   }
   free.sort_by_key(|(name, _, _)| name.to_lowercase());
   busy.sort_by_key(|(name, _)| name.to_lowercase());
   let tiles = build::row(0, Gap::Small)?;
   build::add(
      &tiles,
      build::stat("Probably free", &free.len().to_string(), None, Some(GREEN)),
   );
   build::add(
      &tiles,
      build::stat(
         "Online but busy",
         &busy.len().to_string(),
         None,
         Some(AMBER),
      ),
   );
   column.put(&tiles, None);
   build::add(&column, build::button(RELOAD, "Refresh", ButtonLook::Bare));
   let card = build::card(Some("Probably free to talk"), Some(GREEN))?;
   if free.is_empty() {
      build::add(
         &card,
         build::text(
            if presence::seeded() {
               "Nobody looks free right now."
            } else {
               "Still learning who is online. This fills in a few seconds after Discord connects."
            },
            Lettering::Quiet,
         ),
      );
   }
   let mut shown = Vec::new();
   for (index, (name, user, presence)) in (0u32..).zip(&free) {
      let line = build::row(0, Gap::Small)?;
      let mut words = name.clone();
      if let Some(custom) = &presence.custom {
         words.push_str(&format!(" \u{b7} {custom}"));
      }
      if let Some(music) = presence.listening() {
         words.push_str(&format!(" \u{b7} listening to {}", music.name));
      }
      build::add(&line, build::text(&words, Lettering::Normal));
      build::add(
         &line,
         build::button(ROWS + index, &format!("Message {name}"), ButtonLook::Second),
      );
      card.put(&line, None);
      shown.push(*user);
   }
   column.put(&card, None);
   if !busy.is_empty() {
      let card = build::card(Some("Online but busy"), Some(AMBER))?;
      for (name, reason) in &busy {
         build::add(
            &card,
            build::text(&format!("{name} \u{b7} {reason}"), Lettering::Quiet),
         );
      }
      column.put(&card, None);
   }
   build::add(
      &column,
      build::text(
         "Free means online, not on do not disturb or away, not playing and not in a voice channel you can see.",
         Lettering::Quiet,
      ),
   );
   STATE.with_borrow_mut(|state| state.shown = shown);
   Some(column)
}

async fn refresh() {
   if page::is_open() {
      page::fill(build().await);
   }
}

async fn open() {
   presence::load_friends().await;
   if page::open("Who is free", PAGE_ROOT) {
      refresh().await;
   }
}

async fn message(user: u64) {
   let row = cache::first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.id') FROM channels \
       WHERE json_extract(CAST(v AS TEXT), '$.type') = 1 \
       AND (json_extract(CAST(v AS TEXT), '$.recipient_ids[0]') = ? \
       OR json_extract(CAST(v AS TEXT), '$.recipients[0].id') = ?) LIMIT 1",
      vec![user.to_string(), user.to_string()],
   )
   .await;
   let Some(channel) = cache::cell_text(row.first()).and_then(|id| id.parse::<u64>().ok()) else {
      screen::toast("You have no chat with them yet. Open their profile to write to them");
      return;
   };
   if travel::to_channel(None, channel).is_err() {
      screen::toast("Couldn't open your chat");
   }
}

struct FreeFriends;

#[velacord_sdk::plugin(
   description: "Shows which friends are online and probably free to talk, not playing, not in voice and not on do not disturb, with /free",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FreeFriends {
   async fn start() -> Result<(), String> {
      options::show(&[opts::button(
         "open",
         "See who is free",
         "Lists friends who are online and probably free to talk",
      )]);
      let all = Only::ALL;
      let mut events = presence::EVENTS.to_vec();
      for event in voice::EVENTS {
         if !events.contains(&event) {
            events.push(event);
         }
      }
      let mut hooks = Vec::new();
      for event in events {
         match events::listen(HOOK_EVENTS, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share who is online with plugins".to_owned());
      }
      let command = commands::add(
         COMMAND,
         "free",
         "See which friends are free to talk",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("no /free: {err:?}")))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
      });
      presence::load_friends().await;
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let event = payload.name.clone();
      let json = payload;
      if presence::EVENTS.contains(&event.as_str()) {
         presence::handle(&event, &json);
      }
      if voice::EVENTS.contains(&event.as_str()) {
         voice::handle(&event, &json);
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
            refresh().await;
            screen::toast("Updated");
         },
         (tag, Touch::Pressed) if tag >= ROWS => {
            let user = STATE.with_borrow(|state| state.shown.get((tag - ROWS) as usize).copied());
            if let Some(user) = user {
               message(user).await;
            }
         },
         _ => {},
      }
   }
}
