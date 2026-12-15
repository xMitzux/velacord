mod cache;
mod clock;
mod kit;
mod opts;
mod page;
mod presence;
mod voice;

use std::cell::RefCell;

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
      toast,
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
   hooks:   Vec<Subscription>,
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
   if presence.acts.iter().any(|act| act.kind == presence::STREAMING) {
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
   let column = kit::column(0, Space::Md)?;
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
   let tiles = kit::row(0, Space::Sm)?;
   kit::add(&tiles, kit::stat("Probably free", &free.len().to_string(), None, Some(GREEN)));
   kit::add(&tiles, kit::stat("Online but busy", &busy.len().to_string(), None, Some(AMBER)));
   column.insert(&tiles, None);
   kit::add(&column, kit::button(RELOAD, "Refresh", ButtonStyle::Ghost));
   let card = kit::card(Some("Probably free to talk"), Some(GREEN))?;
   if free.is_empty() {
      kit::add(
         &card,
         kit::text(
            if presence::seeded() {
               "Nobody looks free right now."
            } else {
               "Still learning who is online. This fills in a few seconds after Discord connects."
            },
            TextStyle::Muted,
         ),
      );
   }
   let mut shown = Vec::new();
   for (index, (name, user, presence)) in (0u32..).zip(&free) {
      let line = kit::row(0, Space::Sm)?;
      let mut words = name.clone();
      if let Some(custom) = &presence.custom {
         words.push_str(&format!(" \u{b7} {custom}"));
      }
      if let Some(music) = presence.listening() {
         words.push_str(&format!(" \u{b7} listening to {}", music.name));
      }
      kit::add(&line, kit::text(&words, TextStyle::Body));
      kit::add(&line, kit::button(ROWS + index, &format!("Message {name}"), ButtonStyle::Secondary));
      card.insert(&line, None);
      shown.push(*user);
   }
   column.insert(&card, None);
   if !busy.is_empty() {
      let card = kit::card(Some("Online but busy"), Some(AMBER))?;
      for (name, reason) in &busy {
         kit::add(&card, kit::text(&format!("{name} \u{b7} {reason}"), TextStyle::Muted));
      }
      column.insert(&card, None);
   }
   kit::add(
      &column,
      kit::text(
         "Free means online, not on do not disturb or away, not playing and not in a voice channel you can see.",
         TextStyle::Muted,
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
      toast("You have no chat with them yet. Open their profile to write to them");
      return;
   };
   if open_channel(None, channel).is_err() {
      toast("Couldn't open your chat");
   }
}

struct FreeFriends;

#[velacord_sdk::plugin(
   grants: [gateway, navigation],
   description: "Shows which friends are online and probably free to talk, not playing, not in voice and not on do not disturb, with /free",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FreeFriends {
   async fn init() -> Result<(), String> {
      define(&[opts::button("open", "See who is free", "Lists friends who are online and probably free to talk")]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut events = presence::EVENTS.to_vec();
      for event in voice::EVENTS {
         if !events.contains(&event) {
            events.push(event);
         }
      }
      let mut hooks = Vec::new();
      for event in events {
         match subscribe(HOOK_EVENTS, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share who is online with plugins".to_owned());
      }
      let command = register(COMMAND, "free", "See which friends are free to talk", None)
         .inspect_err(|err| write(Level::Info, &format!("no /free: {err:?}")))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
      });
      presence::load_friends().await;
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let event = payload.event();
      let json = payload.json();
      if presence::EVENTS.contains(&event.as_str()) {
         presence::handle(&event, &json);
      }
      if voice::EVENTS.contains(&event.as_str()) {
         voice::handle(&event, &json);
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
            refresh().await;
            toast("Updated");
         },
         (tag, Event::Press) if tag >= ROWS => {
            let user = STATE.with_borrow(|state| state.shown.get((tag - ROWS) as usize).copied());
            if let Some(user) = user {
               message(user).await;
            }
         },
         _ => {},
      }
   }
}
