use velacord_sdk::{
   ToJson as _,
   build,
};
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
   store,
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
const HOOK_SAVE: u32 = 2;
const HOOK_FRIENDS: u32 = 3;
const COMMAND: u32 = 4;
const PAGE_ROOT: u32 = 10;
const WIPE: u32 = 11;
const EXPORT: u32 = 12;
const ROWS: u32 = 1000;
const KEY: &str = "streams";
const KEEP: usize = 300;
const SHOWN: usize = 60;
const SAVE_DELAY_MS: u32 = 5000;
const WEEK_MS: u64 = 7 * 86_400_000;
const RED: u32 = 0xED_4245;
const VIOLET: u32 = 0x7C_5CF6;
const BLUE: u32 = 0x5B_8DEF;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Stream {
   user:    u64,
   name:    String,
   channel: u64,
   guild:   Option<u64>,
   place:   String,
   start:   u64,
   end:     u64,
   late:    bool,
}

#[derive(Default)]
struct State {
   hooks:    Vec<Listener>,
   command:  Option<Command>,
   friends:  HashSet<u64>,
   everyone: bool,
   mine:     bool,
   open:     HashMap<u64, usize>,
   shown:    Vec<(u64, Option<u64>)>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static STREAMS: RefCell<Option<Vec<Stream>>> = const { RefCell::new(None) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
}

fn with_streams<R>(work: impl FnOnce(&mut Vec<Stream>) -> R) -> R {
   STREAMS.with_borrow_mut(|streams| {
      let list = streams.get_or_insert_with(|| {
         let mut saved = store::load::<Vec<Stream>>(KEY).unwrap_or_default();
         for stream in &mut saved {
            if stream.end == 0 {
               stream.end = stream.start;
            }
         }
         saved
      });
      work(list)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let json = with_streams(|streams| {
      if streams.len() > KEEP {
         let extra = streams.len() - KEEP;
         streams.drain(..extra);
         STATE.with_borrow_mut(|state| {
            state.open.retain(|_, index| *index >= extra);
            for index in state.open.values_mut() {
               *index -= extra;
            }
         });
      }
      streams.to_json()
   });
   if let Err(err) = store::write(KEY, &json) {
      app::warn(&format!("saving stream history: {}", err.name()));
      screen::toast("Couldn't save the stream history");
   }
}

fn followed(user: u64) -> bool {
   STATE.with_borrow(|state| {
      if Some(user) == app::me() {
         return state.mine;
      }
      state.everyone || state.friends.contains(&user)
   })
}

fn close(user: u64, at: u64) {
   let Some(index) = STATE.with_borrow_mut(|state| state.open.remove(&user)) else {
      return;
   };
   with_streams(|streams| {
      if let Some(stream) = streams.get_mut(index) {
         stream.end = at;
      }
   });
   save_soon();
}

async fn begin(user: u64, voice: voice::Voice, late: bool) {
   let name = cache::user_name(user).await;
   let place = cache::place_label(voice.channel, voice.guild).await;
   let at = app::clock();
   let index = with_streams(|streams| {
      streams.push(Stream {
         user,
         name,
         channel: voice.channel,
         guild: voice.guild,
         place,
         start: at,
         end: 0,
         late,
      });
      streams.len() - 1
   });
   STATE.with_borrow_mut(|state| state.open.insert(user, index));
   save_soon();
}

async fn on_change(change: voice::Change) {
   if change.stopped_stream() {
      close(change.user, app::clock());
   }
   if change.started_stream()
      && let Some(after) = change.after
      && followed(change.user)
   {
      begin(change.user, after, change.seeding).await;
   }
}

fn length(stream: &Stream) -> String {
   let end = if stream.end == 0 {
      app::clock()
   } else {
      stream.end
   };
   clock::span(end.saturating_sub(stream.start))
}

fn build() -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let streams = with_streams(|streams| streams.clone());
   let at = app::clock();
   let week = streams
      .iter()
      .filter(|stream| at.saturating_sub(stream.start) < WEEK_MS)
      .collect::<Vec<_>>();
   let live = streams.iter().filter(|stream| stream.end == 0).count();
   let mut per_person: HashMap<String, u64> = HashMap::new();
   for stream in &week {
      let end = if stream.end == 0 { at } else { stream.end };
      *per_person.entry(stream.name.clone()).or_default() += end.saturating_sub(stream.start);
   }
   let top = per_person.into_iter().max_by_key(|(_, ms)| *ms);
   let tiles = build::row(0, Gap::Small)?;
   build::add(
      &tiles,
      build::stat("Live now", &live.to_string(), None, Some(RED)),
   );
   build::add(
      &tiles,
      build::stat(
         "Streams in 7 days",
         &week.len().to_string(),
         None,
         Some(VIOLET),
      ),
   );
   match top {
      Some((name, ms)) => {
         build::add(
            &tiles,
            build::stat(
               "Streamed the most",
               &name,
               Some(&format!("{} in 7 days", clock::span(ms))),
               Some(BLUE),
            ),
         )
      },
      None => {
         build::add(
            &tiles,
            build::stat("Streamed the most", "\u{2014}", None, Some(BLUE)),
         )
      },
   }
   column.put(&tiles, None);
   if streams.is_empty() {
      build::add(
         &column,
         build::text(
            "No streams seen yet. Streams by your friends show up here while your Discord is open.",
            Lettering::Quiet,
         ),
      );
   }
   let mut shown = Vec::new();
   for (index, stream) in (0u32..).zip(streams.iter().rev().take(SHOWN)) {
      let running = stream.end == 0;
      let card = build::card(Some(&stream.name), Some(if running { RED } else { VIOLET }))?;
      let when = if running {
         format!(
            "Live now for {} \u{b7} since {}",
            length(stream),
            clock::time(stream.start)
         )
      } else if clock::day(stream.start) == clock::day(stream.end) {
         format!(
            "{}\u{2013}{} \u{b7} {}",
            clock::stamp(stream.start),
            clock::time(stream.end),
            length(stream)
         )
      } else {
         format!(
            "{} until {} \u{b7} {}",
            clock::stamp(stream.start),
            clock::stamp(stream.end),
            length(stream)
         )
      };
      build::add(
         &card,
         build::text(&format!("In {}", stream.place), Lettering::Normal),
      );
      build::add(&card, build::text(&when, Lettering::Quiet));
      if stream.late {
         build::add(
            &card,
            build::text(
               "Was already live when first seen, so it started earlier",
               Lettering::Quiet,
            ),
         );
      }
      build::add(
         &card,
         build::button(ROWS + index, "Open the channel", ButtonLook::Bare),
      );
      column.put(&card, None);
      shown.push((stream.channel, stream.guild));
   }
   STATE.with_borrow_mut(|state| state.shown = shown);
   let footer = build::row(0, Gap::Small)?;
   build::add(
      &footer,
      build::button(EXPORT, "Copy as JSON", ButtonLook::Second),
   );
   build::add(
      &footer,
      build::button(WIPE, "Delete the stream history", ButtonLook::Danger),
   );
   column.put(&footer, None);
   build::add(
      &column,
      build::text(
         "Only streams seen while your Discord is open. Keeps the last 300.",
         Lettering::Quiet,
      ),
   );
   Some(column)
}

fn open() {
   if page::open("Stream history", PAGE_ROOT) {
      page::fill(build());
   }
}

async fn wipe() {
   let picked = screen::ask(
      Some("Delete the stream history?".to_owned()),
      Some("This deletes every stream saved so far.".to_owned()),
      screen::risky_or_cancel("Delete"),
   )
   .await;
   if picked != Some(0) {
      screen::toast("Nothing was deleted");
      return;
   }
   with_streams(Vec::clear);
   STATE.with_borrow_mut(|state| state.open.clear());
   save_now();
   screen::toast("Stream history deleted");
   page::fill(build());
}

fn load_options() {
   STATE.with_borrow_mut(|state| {
      state.everyone = opts::flag("everyone", false);
      state.mine = opts::flag("mine", false);
   });
}

struct StreamHistory;

#[velacord_sdk::plugin(
   description: "Keeps a history of who went live in voice, where, when and for how long, so you can see what you missed with /streams",
   warning: "Saves who streamed, where and when on this PC",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StreamHistory {
   async fn start() -> Result<(), String> {
      options::show(&[
         opts::switch(
            "everyone",
            "Everyone, not only friends",
            "Also save streams by people in your servers who are not your friends",
            false,
         ),
         opts::switch(
            "mine",
            "My own streams",
            "Also save the streams you start",
            false,
         ),
         opts::button(
            "open",
            "Open the stream history",
            "Shows who went live and for how long",
         ),
         opts::button(
            "wipe",
            "Delete the stream history",
            "Deletes every stream saved so far",
         ),
      ]);
      load_options();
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
      for event in ["RELATIONSHIP_ADD", "RELATIONSHIP_REMOVE"] {
         if let Ok(hook) = events::listen(HOOK_FRIENDS, event, all) {
            hooks.push(hook);
         }
      }
      let command = commands::add(
         COMMAND,
         "streams",
         "See who went live and for how long",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("no /streams: {err:?}")))
      .ok();
      let friends = cache::friends().await.unwrap_or_default();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
         state.friends = friends;
      });
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      if tag == HOOK_FRIENDS {
         if let Some(friends) = cache::friends().await {
            STATE.with_borrow_mut(|state| state.friends = friends);
         }
         return;
      }
      for change in voice::net(voice::handle(&payload.name.clone(), payload)) {
         on_change(change).await;
      }
      if page::is_open() {
         page::fill(build());
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         app::sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open();
      commands::Answer::Nothing
   }

   async fn changed(_key: String, _value: options::Value) {
      load_options();
   }

   async fn pressed(key: String) {
      match key.as_str() {
         "open" => open(),
         "wipe" => wipe().await,
         _ => {},
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => page::close(),
         (WIPE, Touch::Pressed) => wipe().await,
         (EXPORT, Touch::Pressed) => {
            screen::copy(&with_streams(|streams| streams.to_json()));
            screen::toast("Copied the stream history as JSON");
         },
         (tag, Touch::Pressed) if tag >= ROWS => {
            let picked = STATE.with_borrow(|state| state.shown.get((tag - ROWS) as usize).copied());
            if let Some((channel, guild)) = picked
               && travel::to_channel(guild, channel).is_err()
            {
               screen::toast("Couldn't open that channel");
            }
         },
         _ => {},
      }
   }
}
