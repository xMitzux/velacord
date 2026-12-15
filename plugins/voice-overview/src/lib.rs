mod cache;
mod clock;
mod kit;
mod opts;
mod page;
mod voice;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      HashMap,
      HashSet,
   },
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
      defer,
      now,
      sleep,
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

const HOOK_VOICE: u32 = 1;
const HOOK_REFRESH: u32 = 2;
const COMMAND: u32 = 3;
const PAGE_ROOT: u32 = 10;
const RELOAD: u32 = 11;
const SHOW_ALL: u32 = 12;
const SHOW_FRIENDS: u32 = 13;
const SHOW_LIVE: u32 = 14;
const ROWS: u32 = 1000;
const CHANNEL_LIMIT: usize = 40;
const PEOPLE_PER_CHANNEL: usize = 12;
const REFRESH_MS: u32 = 2000;

const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const RED: u32 = 0xED_4245;
const BLUE: u32 = 0x5B_8DEF;

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
   All,
   Friends,
   Live,
}

struct Room {
   channel: u64,
   guild:   Option<u64>,
   people:  Vec<(u64, voice::Voice)>,
   friends: usize,
   live:    usize,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Subscription>,
   command: Option<Command>,
   friends: HashSet<u64>,
   shown:   Vec<(u64, Option<u64>)>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static FILTER: Flag<View> = const { Flag::new(View::All) };
   static WAITING: Flag<bool> = const { Flag::new(false) };
}

fn rooms() -> Vec<Room> {
   let friends = STATE.with_borrow(|state| state.friends.clone());
   let mut grouped: HashMap<u64, Room> = HashMap::new();
   for (user, voice) in voice::everyone() {
      let room = grouped.entry(voice.channel).or_insert_with(|| Room {
         channel: voice.channel,
         guild:   voice.guild,
         people:  Vec::new(),
         friends: 0,
         live:    0,
      });
      if friends.contains(&user) {
         room.friends += 1;
      }
      if voice.stream {
         room.live += 1;
      }
      room.people.push((user, voice));
   }
   let filter = FILTER.get();
   let mut list = grouped
      .into_values()
      .filter(|room| match filter {
         View::All => true,
         View::Friends => room.friends > 0,
         View::Live => room.live > 0,
      })
      .collect::<Vec<_>>();
   for room in &mut list {
      room.people.sort_by_key(|(user, voice)| (!friends.contains(user), voice.since));
   }
   list.sort_by_key(|room| (std::cmp::Reverse(room.friends), std::cmp::Reverse(room.people.len())));
   list
}

fn person_line(name: &str, voice: &voice::Voice, friend: bool) -> String {
   let mut parts = vec![name.to_owned()];
   if friend {
      parts.push("friend".to_owned());
   }
   if voice.stream {
      parts.push("live".to_owned());
   }
   if voice.video {
      parts.push("camera on".to_owned());
   }
   if voice.deaf {
      parts.push("deafened".to_owned());
   } else if voice.mute {
      parts.push("muted".to_owned());
   }
   parts.push(clock::span(now().saturating_sub(voice.since)));
   parts.join(" \u{b7} ")
}

fn filter_button(tag: u32, label: &str, mine: View) -> Option<Node> {
   let style = if FILTER.get() == mine {
      ButtonStyle::Primary
   } else {
      ButtonStyle::Secondary
   };
   kit::button(tag, label, style)
}

async fn build() -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let list = rooms();
   let everyone = voice::everyone();
   let friends = STATE.with_borrow(|state| state.friends.clone());
   let tiles = kit::row(0, Space::Sm)?;
   let occupied = everyone.iter().map(|(_, voice)| voice.channel).collect::<HashSet<_>>().len();
   kit::add(&tiles, kit::stat("Voice channels in use", &occupied.to_string(), None, Some(VIOLET)));
   kit::add(&tiles, kit::stat("People in voice", &everyone.len().to_string(), None, Some(BLUE)));
   kit::add(
      &tiles,
      kit::stat(
         "Friends in voice",
         &everyone.iter().filter(|(user, _)| friends.contains(user)).count().to_string(),
         None,
         Some(GREEN),
      ),
   );
   kit::add(
      &tiles,
      kit::stat(
         "Live now",
         &everyone.iter().filter(|(_, voice)| voice.stream).count().to_string(),
         None,
         Some(RED),
      ),
   );
   column.insert(&tiles, None);
   let filters = kit::row(0, Space::Sm)?;
   kit::add(&filters, filter_button(SHOW_ALL, "All channels", View::All));
   kit::add(&filters, filter_button(SHOW_FRIENDS, "With friends", View::Friends));
   kit::add(&filters, filter_button(SHOW_LIVE, "Someone live", View::Live));
   kit::add(&filters, kit::button(RELOAD, "Refresh", ButtonStyle::Ghost));
   column.insert(&filters, None);
   if list.is_empty() {
      kit::add(
         &column,
         kit::text(
            match FILTER.get() {
               View::All => "Nobody is in a voice channel you can see right now.",
               View::Friends => "None of your friends is in a voice channel you can see right now.",
               View::Live => "Nobody is live in a voice channel you can see right now.",
            },
            TextStyle::Muted,
         ),
      );
   }
   let mut shown = Vec::new();
   for (index, room) in (0u32..).zip(list.iter().take(CHANNEL_LIMIT)) {
      let title = cache::place_label(room.channel, room.guild).await;
      let accent = if room.live > 0 {
         RED
      } else if room.friends > 0 {
         GREEN
      } else {
         VIOLET
      };
      let card = kit::card(
         Some(&format!("{title} \u{b7} {}", cache::plural(room.people.len() as u64, "person", "people"))),
         Some(accent),
      )?;
      for (user, voice) in room.people.iter().take(PEOPLE_PER_CHANNEL) {
         let name = cache::user_name(*user).await;
         kit::add(&card, kit::text(&person_line(&name, voice, friends.contains(user)), TextStyle::Body));
      }
      let more = room.people.len().saturating_sub(PEOPLE_PER_CHANNEL);
      if more > 0 {
         kit::add(&card, kit::text(&format!("and {more} more"), TextStyle::Muted));
      }
      kit::add(&card, kit::button(ROWS + index, "Open", ButtonStyle::Secondary));
      column.insert(&card, None);
      shown.push((room.channel, room.guild));
   }
   if list.len() > CHANNEL_LIMIT {
      kit::add(
         &column,
         kit::text(
            &format!("{} more channels are not shown.", list.len() - CHANNEL_LIMIT),
            TextStyle::Muted,
         ),
      );
   }
   kit::add(
      &column,
      kit::text(
         "Only shows voice channels Discord has told this app about since it started. Opening a channel shows it, it does not join the call.",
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
   if let Some(friends) = cache::friends().await {
      STATE.with_borrow_mut(|state| state.friends = friends);
   }
   if page::open("Voice right now", PAGE_ROOT) {
      refresh().await;
   }
}

fn refresh_soon() {
   if page::is_open() && !WAITING.replace(true) {
      defer(HOOK_REFRESH, 0);
   }
}

fn open_room(index: u32) {
   let picked = STATE.with_borrow(|state| state.shown.get(index as usize).copied());
   let Some((channel, guild)) = picked else {
      return;
   };
   if let Err(err) = open_channel(guild, channel) {
      write(Level::Info, &format!("opening a voice channel: {}", err.name()));
      toast("Couldn't open that channel");
   }
}

struct VoiceOverview;

#[velacord_sdk::plugin(
   grants: [gateway, navigation],
   description: "Shows every voice channel in your servers that has people in it right now, with who is inside, who is live and your friends on top, with /voicenow",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoiceOverview {
   async fn init() -> Result<(), String> {
      define(&[opts::button("open", "Open voice right now", "Shows who is in voice in your servers")]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for event in voice::EVENTS {
         match subscribe(HOOK_VOICE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share voice updates with plugins".to_owned());
      }
      let command = register(COMMAND, "voicenow", "See who is in voice in your servers right now", None)
         .inspect_err(|err| write(Level::Info, &format!("no /voicenow: {err:?}")))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
      });
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let changes = voice::handle(&payload.event(), &payload.json());
      if !changes.is_empty() {
         refresh_soon();
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == HOOK_REFRESH {
         sleep(REFRESH_MS).await;
         WAITING.set(false);
         refresh().await;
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
         (SHOW_ALL, Event::Press) => {
            FILTER.set(View::All);
            refresh().await;
         },
         (SHOW_FRIENDS, Event::Press) => {
            FILTER.set(View::Friends);
            refresh().await;
         },
         (SHOW_LIVE, Event::Press) => {
            FILTER.set(View::Live);
            refresh().await;
         },
         (tag, Event::Press) if tag >= ROWS => open_room(tag - ROWS),
         _ => {},
      }
   }
}
