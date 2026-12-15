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
      current_user,
      defer,
      now,
      sleep,
   },
   log::{
      Level,
      write,
   },
   navigation::open_channel,
   settings::{
      Value as SettingValue,
      define,
   },
   storage,
   types::Place,
   ui::{
      ButtonStyle,
      Choice,
      Node,
      Space,
      TextStyle,
      choose,
      copy,
      toast,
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
   hooks:    Vec<Subscription>,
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
         let mut saved = storage::get(KEY)
            .and_then(|text| Vec::<Stream>::parse(&text))
            .unwrap_or_default();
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
      defer(HOOK_SAVE, 0);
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
   if let Err(err) = storage::set(KEY, &json) {
      write(Level::Warn, &format!("saving stream history: {}", err.name()));
      toast("Couldn't save the stream history");
   }
}

fn followed(user: u64) -> bool {
   STATE.with_borrow(|state| {
      if Some(user) == current_user() {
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
   let at = now();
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
      close(change.user, now());
   }
   if change.started_stream()
      && let Some(after) = change.after
      && followed(change.user)
   {
      begin(change.user, after, change.seeding).await;
   }
}

fn length(stream: &Stream) -> String {
   let end = if stream.end == 0 { now() } else { stream.end };
   clock::span(end.saturating_sub(stream.start))
}

fn build() -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let streams = with_streams(|streams| streams.clone());
   let at = now();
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
   let tiles = kit::row(0, Space::Sm)?;
   kit::add(&tiles, kit::stat("Live now", &live.to_string(), None, Some(RED)));
   kit::add(&tiles, kit::stat("Streams in 7 days", &week.len().to_string(), None, Some(VIOLET)));
   match top {
      Some((name, ms)) => kit::add(
         &tiles,
         kit::stat("Streamed the most", &name, Some(&format!("{} in 7 days", clock::span(ms))), Some(BLUE)),
      ),
      None => kit::add(&tiles, kit::stat("Streamed the most", "\u{2014}", None, Some(BLUE))),
   }
   column.insert(&tiles, None);
   if streams.is_empty() {
      kit::add(
         &column,
         kit::text(
            "No streams seen yet. Streams by your friends show up here while your Discord is open.",
            TextStyle::Muted,
         ),
      );
   }
   let mut shown = Vec::new();
   for (index, stream) in (0u32..).zip(streams.iter().rev().take(SHOWN)) {
      let running = stream.end == 0;
      let card = kit::card(Some(&stream.name), Some(if running { RED } else { VIOLET }))?;
      let when = if running {
         format!("Live now for {} \u{b7} since {}", length(stream), clock::time(stream.start))
      } else if clock::day(stream.start) == clock::day(stream.end) {
         format!("{}\u{2013}{} \u{b7} {}", clock::stamp(stream.start), clock::time(stream.end), length(stream))
      } else {
         format!("{} until {} \u{b7} {}", clock::stamp(stream.start), clock::stamp(stream.end), length(stream))
      };
      kit::add(&card, kit::text(&format!("In {}", stream.place), TextStyle::Body));
      kit::add(&card, kit::text(&when, TextStyle::Muted));
      if stream.late {
         kit::add(&card, kit::text("Was already live when first seen, so it started earlier", TextStyle::Muted));
      }
      kit::add(&card, kit::button(ROWS + index, "Open the channel", ButtonStyle::Ghost));
      column.insert(&card, None);
      shown.push((stream.channel, stream.guild));
   }
   STATE.with_borrow_mut(|state| state.shown = shown);
   let footer = kit::row(0, Space::Sm)?;
   kit::add(&footer, kit::button(EXPORT, "Copy as JSON", ButtonStyle::Secondary));
   kit::add(&footer, kit::button(WIPE, "Delete the stream history", ButtonStyle::Danger));
   column.insert(&footer, None);
   kit::add(
      &column,
      kit::text("Only streams seen while your Discord is open. Keeps the last 300.", TextStyle::Muted),
   );
   Some(column)
}

fn open() {
   if page::open("Stream history", PAGE_ROOT) {
      page::fill(build());
   }
}

async fn wipe() {
   let picked = choose(
      Some("Delete the stream history?".to_owned()),
      Some("This deletes every stream saved so far.".to_owned()),
      vec![
         Choice {
            label:  "Delete".to_owned(),
            icon:   None,
            danger: true,
         },
         Choice {
            label:  "Cancel".to_owned(),
            icon:   None,
            danger: false,
         },
      ],
   )
   .await;
   if picked != Some(0) {
      toast("Nothing was deleted");
      return;
   }
   with_streams(Vec::clear);
   STATE.with_borrow_mut(|state| state.open.clear());
   save_now();
   toast("Stream history deleted");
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
   grants: [gateway, navigation],
   description: "Keeps a history of who went live in voice, where, when and for how long, so you can see what you missed with /streams",
   warning: "Saves who streamed, where and when on this PC",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StreamHistory {
   async fn init() -> Result<(), String> {
      define(&[
         opts::switch(
            "everyone",
            "Everyone, not only friends",
            "Also save streams by people in your servers who are not your friends",
            false,
         ),
         opts::switch("mine", "My own streams", "Also save the streams you start", false),
         opts::button("open", "Open the stream history", "Shows who went live and for how long"),
         opts::button("wipe", "Delete the stream history", "Deletes every stream saved so far"),
      ]);
      load_options();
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
      for event in ["RELATIONSHIP_ADD", "RELATIONSHIP_REMOVE"] {
         if let Ok(hook) = subscribe(HOOK_FRIENDS, event, all) {
            hooks.push(hook);
         }
      }
      let command = register(COMMAND, "streams", "See who went live and for how long", None)
         .inspect_err(|err| write(Level::Info, &format!("no /streams: {err:?}")))
         .ok();
      let friends = cache::friends().await.unwrap_or_default();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
         state.friends = friends;
      });
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      if tag == HOOK_FRIENDS {
         if let Some(friends) = cache::friends().await {
            STATE.with_borrow_mut(|state| state.friends = friends);
         }
         return;
      }
      for change in voice::net(voice::handle(&payload.event(), &payload.json())) {
         on_change(change).await;
      }
      if page::is_open() {
         page::fill(build());
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open();
      Outcome::None
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      load_options();
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         "open" => open(),
         "wipe" => wipe().await,
         _ => {},
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => page::close(),
         (WIPE, Event::Press) => wipe().await,
         (EXPORT, Event::Press) => {
            copy(&with_streams(|streams| streams.to_json()));
            toast("Copied the stream history as JSON");
         },
         (tag, Event::Press) if tag >= ROWS => {
            let picked = STATE.with_borrow(|state| state.shown.get((tag - ROWS) as usize).copied());
            if let Some((channel, guild)) = picked
               && open_channel(guild, channel).is_err()
            {
               toast("Couldn't open that channel");
            }
         },
         _ => {},
      }
   }
}
