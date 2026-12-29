mod cache;
mod clock;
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
   hooks:   Vec<Listener>,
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
      let room = grouped.entry(voice.channel).or_insert_with(|| {
         Room {
            channel: voice.channel,
            guild:   voice.guild,
            people:  Vec::new(),
            friends: 0,
            live:    0,
         }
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
      .filter(|room| {
         match filter {
            View::All => true,
            View::Friends => room.friends > 0,
            View::Live => room.live > 0,
         }
      })
      .collect::<Vec<_>>();
   for room in &mut list {
      room
         .people
         .sort_by_key(|(user, voice)| (!friends.contains(user), voice.since));
   }
   list.sort_by_key(|room| {
      (
         std::cmp::Reverse(room.friends),
         std::cmp::Reverse(room.people.len()),
      )
   });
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
   parts.push(clock::span(app::clock().saturating_sub(voice.since)));
   parts.join(" \u{b7} ")
}

fn filter_button(tag: u32, label: &str, mine: View) -> Option<Node> {
   let style = if FILTER.get() == mine {
      ButtonLook::Main
   } else {
      ButtonLook::Second
   };
   build::button(tag, label, style)
}

async fn build() -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let list = rooms();
   let everyone = voice::everyone();
   let friends = STATE.with_borrow(|state| state.friends.clone());
   let tiles = build::row(0, Gap::Small)?;
   let occupied = everyone
      .iter()
      .map(|(_, voice)| voice.channel)
      .collect::<HashSet<_>>()
      .len();
   build::add(
      &tiles,
      build::stat(
         "Voice channels in use",
         &occupied.to_string(),
         None,
         Some(VIOLET),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "People in voice",
         &everyone.len().to_string(),
         None,
         Some(BLUE),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Friends in voice",
         &everyone
            .iter()
            .filter(|(user, _)| friends.contains(user))
            .count()
            .to_string(),
         None,
         Some(GREEN),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Live now",
         &everyone
            .iter()
            .filter(|(_, voice)| voice.stream)
            .count()
            .to_string(),
         None,
         Some(RED),
      ),
   );
   column.put(&tiles, None);
   let filters = build::row(0, Gap::Small)?;
   build::add(&filters, filter_button(SHOW_ALL, "All channels", View::All));
   build::add(
      &filters,
      filter_button(SHOW_FRIENDS, "With friends", View::Friends),
   );
   build::add(
      &filters,
      filter_button(SHOW_LIVE, "Someone live", View::Live),
   );
   build::add(&filters, build::button(RELOAD, "Refresh", ButtonLook::Bare));
   column.put(&filters, None);
   if list.is_empty() {
      build::add(
         &column,
         build::text(
            match FILTER.get() {
               View::All => "Nobody is in a voice channel you can see right now.",
               View::Friends => "None of your friends is in a voice channel you can see right now.",
               View::Live => "Nobody is live in a voice channel you can see right now.",
            },
            Lettering::Quiet,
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
      let card = build::card(
         Some(&format!(
            "{title} \u{b7} {}",
            cache::plural(room.people.len() as u64, "person", "people")
         )),
         Some(accent),
      )?;
      for (user, voice) in room.people.iter().take(PEOPLE_PER_CHANNEL) {
         let name = cache::user_name(*user).await;
         build::add(
            &card,
            build::text(
               &person_line(&name, voice, friends.contains(user)),
               Lettering::Normal,
            ),
         );
      }
      let more = room.people.len().saturating_sub(PEOPLE_PER_CHANNEL);
      if more > 0 {
         build::add(
            &card,
            build::text(&format!("and {more} more"), Lettering::Quiet),
         );
      }
      build::add(
         &card,
         build::button(ROWS + index, "Open", ButtonLook::Second),
      );
      column.put(&card, None);
      shown.push((room.channel, room.guild));
   }
   if list.len() > CHANNEL_LIMIT {
      build::add(
         &column,
         build::text(
            &format!(
               "{} more channels are not shown.",
               list.len() - CHANNEL_LIMIT
            ),
            Lettering::Quiet,
         ),
      );
   }
   build::add(
      &column,
      build::text(
         "Only shows voice channels Discord has told this app about since it started. Opening a channel shows it, it does not join the call.",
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
   if let Some(friends) = cache::friends().await {
      STATE.with_borrow_mut(|state| state.friends = friends);
   }
   if page::open("Voice right now", PAGE_ROOT) {
      refresh().await;
   }
}

fn refresh_soon() {
   if page::is_open() && !WAITING.replace(true) {
      app::later(HOOK_REFRESH, 0);
   }
}

fn open_room(index: u32) {
   let picked = STATE.with_borrow(|state| state.shown.get(index as usize).copied());
   let Some((channel, guild)) = picked else {
      return;
   };
   if let Err(err) = travel::to_channel(guild, channel) {
      app::note(&format!("opening a voice channel: {}", err.name()));
      screen::toast("Couldn't open that channel");
   }
}

struct VoiceOverview;

#[velacord_sdk::plugin(
   description: "Shows every voice channel in your servers that has people in it right now, with who is inside, who is live and your friends on top, with /voicenow",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoiceOverview {
   async fn start() -> Result<(), String> {
      options::show(&[opts::button(
         "open",
         "Open voice right now",
         "Shows who is in voice in your servers",
      )]);
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for event in voice::EVENTS {
         match events::listen(HOOK_VOICE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share voice updates with plugins".to_owned());
      }
      let command = commands::add(
         COMMAND,
         "voicenow",
         "See who is in voice in your servers right now",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("no /voicenow: {err:?}")))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
      });
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let changes = voice::handle(&payload.name.clone(), payload);
      if !changes.is_empty() {
         refresh_soon();
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_REFRESH {
         app::sleep(REFRESH_MS).await;
         WAITING.set(false);
         refresh().await;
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
         (SHOW_ALL, Touch::Pressed) => {
            FILTER.set(View::All);
            refresh().await;
         },
         (SHOW_FRIENDS, Touch::Pressed) => {
            FILTER.set(View::Friends);
            refresh().await;
         },
         (SHOW_LIVE, Touch::Pressed) => {
            FILTER.set(View::Live);
            refresh().await;
         },
         (tag, Touch::Pressed) if tag >= ROWS => open_room(tag - ROWS),
         _ => {},
      }
   }
}
