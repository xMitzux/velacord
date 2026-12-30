use std::collections::HashMap;

use velacord_sdk::{
   Hold,
   Tree,
   app,
   clock,
   data,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   marks,
   marks::{
      Drawing,
      Marker,
   },
   screen,
   store,
};

const TICK_MS: u32 = 30_000;
const LONGEST_GAP_MS: u64 = 120_000;
const FLUSH_EVERY_MS: u64 = 120_000;
velacord_sdk::options! {
   count_calls = switch(on),
      "Count private calls",
      "Also count time in DM and group calls, not only server voice channels";

   shortest = number(1.0),
      "Shortest time to show (minutes)",
      "Profiles only show the time once you have been together at least this long";
}

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Section,
   Voice,
   Batch,
   Passive,
   Ready,
   Supplemental,
   GuildCreate,
   CallCreate,
   Tick,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Spot {
   channel: u64,
   guild:   Option<u64>,
}

#[derive(Clone, Copy, Default)]
struct Together {
   ms:   u64,
   last: u64,
}

#[derive(Default)]
struct State {
   owner:      Option<u64>,
   voices:     HashMap<u64, Spot>,
   totals:     HashMap<u64, Together>,
   labels:     HashMap<u64, String>,
   counted_at: u64,
   flushed_at: u64,
   dirty:      bool,
   ticking:    bool,
   section:    Option<Marker>,
}

#[derive(Clone, Copy)]
struct Cached {
   count_calls: bool,
   shortest_ms: u64,
}

velacord_sdk::memory! {
   STATE: State;
   OPTIONS: Option<Cached>;
}

fn taken_from_cache(options: &Options) -> Cached {
   let minutes = if options.shortest.is_finite() {
      options.shortest.clamp(0.0, 10_000.0)
   } else {
      1.0
   };
   #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "clamped above"
   )]
   let shortest_ms = (minutes * 60_000.0) as u64;
   Cached {
      count_calls: options.count_calls,
      shortest_ms,
   }
}

fn options() -> Cached {
   OPTIONS
      .with_borrow_mut(|cached| *cached.get_or_insert_with(|| taken_from_cache(&Options::load())))
}

fn storage_key(owner: u64) -> String {
   format!("together:{owner}")
}

fn span(ms: u64) -> String {
   let minutes = ms / 60_000;
   if minutes < 1 {
      return "less than a minute".to_owned();
   }
   if minutes < 60 {
      return format!("{minutes} min");
   }
   let hours = minutes / 60;
   if hours < 24 {
      return format!("{hours} h {} min", minutes % 60);
   }
   format!("{} d {} h", hours / 24, hours % 24)
}

fn label(together: Together) -> String {
   format!(
      "{} together, last on {}",
      span(together.ms),
      clock::short_stamp(together.last)
   )
}

fn invalidate(user: Option<u64>) {
   STATE.with_borrow(|state| {
      if let Some(section) = state.section.as_ref() {
         section.refresh(user);
      }
   });
}

fn load_for(owner: u64) {
   if STATE.with_borrow(|state| state.owner == Some(owner)) {
      return;
   }
   flush(true);
   let mut totals = HashMap::new();
   if let Some(saved) = store::load::<Tree>(&storage_key(owner)) {
      for (key, entry) in saved.entries() {
         let Ok(user) = key.parse::<u64>() else {
            continue;
         };
         let ms = entry.id("ms").unwrap_or(0);
         let last = entry.id("last").unwrap_or(0);
         totals.insert(user, Together { ms, last });
      }
   }
   let labels = totals
      .iter()
      .map(|(user, together)| (*user, label(*together)))
      .collect();
   STATE.with_borrow_mut(|state| {
      state.owner = Some(owner);
      state.totals = totals;
      state.labels = labels;
      state.voices.clear();
      state.counted_at = app::clock();
      state.dirty = false;
   });
   invalidate(None);
}

fn flush(force: bool) {
   let saved = STATE.with_borrow_mut(|state| {
      let owner = state.owner?;
      if !state.dirty {
         return None;
      }
      let at = app::clock();
      if !force && at.saturating_sub(state.flushed_at) < FLUSH_EVERY_MS {
         return None;
      }
      state.dirty = false;
      state.flushed_at = at;
      let body = state
         .totals
         .iter()
         .map(|(user, together)| {
            format!(
               "\"{user}\":{{\"ms\":{},\"last\":{}}}",
               together.ms, together.last
            )
         })
         .collect::<Vec<_>>()
         .join(",");
      Some((storage_key(owner), format!("{{{body}}}")))
   });
   if let Some((key, json)) = saved
      && let Err(err) = store::write(&key, &json)
   {
      app::warn(&format!("voice time was not saved: {err:?}"));
   }
}

fn account() {
   let Some(me) = app::me() else {
      return;
   };
   let count_calls = options().count_calls;
   let at = app::clock();
   let touched = STATE.with_borrow_mut(|state| {
      let gap = at.saturating_sub(state.counted_at).min(LONGEST_GAP_MS);
      state.counted_at = at;
      if state.owner != Some(me) || gap == 0 {
         return Vec::new();
      }
      let Some(mine) = state.voices.get(&me).copied() else {
         return Vec::new();
      };
      if mine.guild.is_none() && !count_calls {
         return Vec::new();
      }
      let others = state
         .voices
         .iter()
         .filter(|(user, spot)| **user != me && spot.channel == mine.channel)
         .map(|(user, _)| *user)
         .collect::<Vec<_>>();
      for user in &others {
         let entry = state.totals.entry(*user).or_default();
         entry.ms = entry.ms.saturating_add(gap);
         entry.last = at;
      }
      if !others.is_empty() {
         state.dirty = true;
      }
      others
         .into_iter()
         .filter_map(|user| state.totals.get(&user).map(|together| (user, *together)))
         .collect::<Vec<_>>()
   });
   if touched.is_empty() {
      return;
   }
   let labels = touched
      .iter()
      .map(|(user, together)| (*user, label(*together)))
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| {
      for (user, text) in labels {
         state.labels.insert(user, text);
      }
   });
   for (user, _) in touched {
      invalidate(Some(user));
   }
}

fn apply(state: &Tree, guild: Option<u64>) {
   let Some(user) = state.id("user_id") else {
      return;
   };
   let guild = state.guild().or(guild);
   let spot = state.channel().map(|channel| Spot { channel, guild });
   STATE.with_borrow_mut(|stored| {
      match spot {
         Some(spot) => {
            stored.voices.insert(user, spot);
         },
         None => {
            stored.voices.remove(&user);
         },
      }
   });
}

fn collect(json: &Tree, guild: Option<u64>, found: &mut Vec<(Tree, Option<u64>)>) {
   match json.sort() {
      data::Kind::List => {
         for item in json.items() {
            collect(&item, guild, found);
         }
      },
      data::Kind::Object => {
         let guild = json.guild().or(guild);
         if json.at("user_id").is_some() {
            if let Some(state) = json.at("") {
               found.push((state, guild));
            }
            return;
         }
         let inner = json.id("id").or(guild);
         for key in ["voice_states", "guilds"] {
            if let Some(list) = json.field(key) {
               collect(&list, if key == "guilds" { None } else { inner }, found);
            }
         }
      },
      _ => {},
   }
}

fn seed(json: &Tree, guild: Option<u64>) {
   let mut found = Vec::new();
   collect(json, guild, &mut found);
   for (state, guild) in found {
      apply(&state, guild);
   }
}

struct VoiceStats;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Shows on someone's profile how long you have spent in voice together",
   warning: "Saves how long you were in voice with each person, on this PC",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoiceStats {
   async fn start() -> Result<(), String> {
      let section = marks::add_section(Hook::Section, "Time in voice together", 0)
         .map_err(|_| "This Discord version has no room on profiles for plugins".to_owned())?;
      let all = Only::ALL;
      events::listen(Hook::Voice, Event::VoiceStateUpdate, all)
         .needed("This Discord version does not report voice changes")?;
      events::watch([
         (Hook::Batch, Event::VoiceStateUpdateBatch),
         (Hook::Passive, Event::PassiveUpdateV2),
         (Hook::Ready, Event::Ready),
         (Hook::Supplemental, Event::ReadySupplemental),
         (Hook::GuildCreate, Event::GuildCreate),
         (Hook::CallCreate, Event::CallCreate),
      ]);
      STATE.with_borrow_mut(|state| {
         state.section = Some(section);
         state.counted_at = app::clock();
         state.flushed_at = app::clock();
      });
      if let Some(me) = app::me() {
         load_for(me);
      }
      app::later(Hook::Tick, 0);
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      let shortest =
         OPTIONS.with_borrow(|cached| cached.map_or(60_000, |cached| cached.shortest_ms));
      let text = STATE.with_borrow(|state| {
         if state.owner == Some(id) {
            return None;
         }
         let together = state.totals.get(&id)?;
         if together.ms < shortest.max(1) {
            return None;
         }
         state.labels.get(&id).cloned()
      })?;
      Some(Drawing::words(text, None))
   }

   async fn later(tag: Hook, _id: u64) {
      if !matches!(tag, Hook::Tick) {
         return;
      }
      if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.ticking, true)) {
         return;
      }
      let _ = options();
      loop {
         app::sleep(TICK_MS).await;
         account();
         flush(false);
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Ready => {
            if let Some(me) = app::me() {
               load_for(me);
            }
            STATE.with_borrow_mut(|state| {
               state.voices.clear();
               state.counted_at = app::clock();
            });
            seed(&json, None);
         },
         Hook::Voice => {
            account();
            apply(&json, None);
            if json.id("user_id") == app::me() && json.channel().is_none() {
               flush(true);
            }
         },
         Hook::Batch | Hook::Supplemental | Hook::GuildCreate | Hook::CallCreate => {
            account();
            let guild = json.guild();
            seed(&json, guild);
         },
         Hook::Passive => {
            account();
            let guild = json.guild();
            for state in json.list("updated_voice_states") {
               apply(&state, guild);
            }
            for user in json.list("removed_voice_states") {
               let Some(user) = user.as_id() else {
                  continue;
               };
               STATE.with_borrow_mut(|state| {
                  if state
                     .voices
                     .get(&user)
                     .is_some_and(|spot| spot.guild == guild)
                  {
                     state.voices.remove(&user);
                  }
               });
            }
         },
         Hook::Section | Hook::Tick => {},
      }
   }

   async fn account(user: u64) {
      account();
      load_for(user);
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(taken_from_cache(&options)));
      invalidate(None);
      screen::toast("Saved");
   }
}
