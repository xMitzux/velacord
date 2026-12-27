use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      local_offset,
      now,
      sleep,
   },
   json::{
      Kind as JsonKind,
      Value as Json,
   },
   log::{
      Level,
      write,
   },
   storage,
   ui::{
      Decorator,
      Piece,
      Rendered,
      add_profile_section,
      toast,
   },
};
use velacord_sdk::Event;

const TICK_MS: u32 = 30_000;
const LONGEST_GAP_MS: u64 = 120_000;
const FLUSH_EVERY_MS: u64 = 120_000;
const DAY_MS: i64 = 86_400_000;
const MONTHS: [&str; 12] = [
   "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "countCalls",
      title = "Count private calls",
      description = "Also count time in DM and group calls, not only server voice channels",
      default = true
   )]
   count_calls: bool,
   #[setting(
      key = "shortest",
      title = "Shortest time to show (minutes)",
      description = "Profiles only show the time once you have been together at least this long",
      default = 1.0
   )]
   shortest:    f64,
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
   section:    Option<Decorator>,
   hooks:      Vec<Subscription>,
}

#[derive(Clone, Copy)]
struct Cached {
   count_calls:  bool,
   shortest_ms:  u64,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static OPTIONS: RefCell<Option<Cached>> = const { RefCell::new(None) };
}

fn cached_from(options: &Options) -> Cached {
   let minutes = if options.shortest.is_finite() {
      options.shortest.clamp(0.0, 10_000.0)
   } else {
      1.0
   };
   #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped above")]
   let shortest_ms = (minutes * 60_000.0) as u64;
   Cached {
      count_calls: options.count_calls,
      shortest_ms,
   }
}

fn options() -> Cached {
   OPTIONS.with_borrow_mut(|cached| *cached.get_or_insert_with(|| cached_from(&Options::load())))
}

fn storage_key(owner: u64) -> String {
   format!("together:{owner}")
}

fn shifted(at: u64) -> i64 {
   let offset = local_offset(at).unwrap_or(0);
   i64::try_from(at)
      .unwrap_or(i64::MAX)
      .saturating_add(i64::from(offset) * 1000)
}

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn civil(days: i64) -> (i64, usize, i64) {
   let guess = 1970 + (days * 400).div_euclid(146_097);
   let year = guess + i64::from(new_year(guess + 1) <= days) - i64::from(new_year(guess) > days);
   let mut left = days - new_year(year);
   let mut month = 0;
   for length in month_lengths(year) {
      if left < length {
         break;
      }
      left -= length;
      month += 1;
   }
   (year, month, left + 1)
}

fn stamp(at: u64) -> String {
   let local = shifted(at);
   let (year, month, day) = civil(local.div_euclid(DAY_MS));
   let ms = local.rem_euclid(DAY_MS);
   format!(
      "{day} {} {year}, {:02}:{:02}",
      MONTHS[month],
      ms / 3_600_000,
      ms / 60_000 % 60
   )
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
      stamp(together.last)
   )
}

fn invalidate(user: Option<u64>) {
   STATE.with_borrow(|state| {
      if let Some(section) = state.section.as_ref() {
         section.invalidate(user);
      }
   });
}

fn load_for(owner: u64) {
   if STATE.with_borrow(|state| state.owner == Some(owner)) {
      return;
   }
   flush(true);
   let mut totals = HashMap::new();
   if let Some(saved) = storage::get(&storage_key(owner)).and_then(|text| Json::parse(&text)) {
      for (key, entry) in saved.entries() {
         let Ok(user) = key.parse::<u64>() else {
            continue;
         };
         let ms = entry.get("ms").and_then(|ms| ms.unsigned()).unwrap_or(0);
         let last = entry.get("last").and_then(|last| last.unsigned()).unwrap_or(0);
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
      state.counted_at = now();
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
      let at = now();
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
      && let Err(err) = storage::set(&key, &json)
   {
      write(Level::Warn, &format!("voice time was not saved: {err:?}"));
   }
}

fn account() {
   let Some(me) = current_user() else {
      return;
   };
   let count_calls = options().count_calls;
   let at = now();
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

fn id(json: &Json, key: &str) -> Option<u64> {
   json.get(key)?.unsigned()
}

fn apply(state: &Json, guild: Option<u64>) {
   let Some(user) = id(state, "user_id") else {
      return;
   };
   let guild = id(state, "guild_id").or(guild);
   let spot = id(state, "channel_id").map(|channel| Spot { channel, guild });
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

fn collect(json: &Json, guild: Option<u64>, found: &mut Vec<(Json, Option<u64>)>) {
   match json.kind() {
      JsonKind::Array => {
         for item in json.items() {
            collect(&item, guild, found);
         }
      },
      JsonKind::Object => {
         let guild = id(json, "guild_id").or(guild);
         if json.get("user_id").is_some() {
            if let Some(copy) = Json::parse(&json.to_text()) {
               found.push((copy, guild));
            }
            return;
         }
         let inner = id(json, "id").or(guild);
         for key in ["voice_states", "guilds"] {
            if let Some(list) = json.get(key) {
               collect(&list, if key == "guilds" { None } else { inner }, found);
            }
         }
      },
      _ => {},
   }
}

fn seed(json: &Json, guild: Option<u64>) {
   let mut found = Vec::new();
   collect(json, guild, &mut found);
   for (state, guild) in found {
      apply(&state, guild);
   }
}

struct VoiceStats;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [gateway],
   description: "Shows on someone's profile how long you have spent in voice together",
   warning: "Saves how long you were in voice with each person, on this PC",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoiceStats {
   async fn init() -> Result<(), String> {
      let section = add_profile_section(Hook::Section.into(), "Time in voice together", 0)
         .map_err(|_| "This Discord version has no room on profiles for plugins".to_owned())?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![
         subscribe(Hook::Voice.into(), Event::VoiceStateUpdate.name(), all)
            .map_err(|_| "This Discord version does not report voice changes".to_owned())?,
      ];
      for (hook, event) in [
         (Hook::Batch, Event::VoiceStateUpdateBatch),
         (Hook::Passive, Event::PassiveUpdateV2),
         (Hook::Ready, Event::Ready),
         (Hook::Supplemental, Event::ReadySupplemental),
         (Hook::GuildCreate, Event::GuildCreate),
         (Hook::CallCreate, Event::CallCreate),
      ] {
         match subscribe(hook.into(), event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("{} is not followed: {err:?}", event.name())),
         }
      }
      STATE.with_borrow_mut(|state| {
         state.section = Some(section);
         state.hooks = hooks;
         state.counted_at = now();
         state.flushed_at = now();
      });
      if let Some(me) = current_user() {
         load_for(me);
      }
      defer(Hook::Tick.into(), 0);
      Ok(())
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      let shortest = OPTIONS.with_borrow(|cached| cached.map_or(60_000, |cached| cached.shortest_ms));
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
      Some(Rendered {
         pieces: vec![Piece {
            text,
            color: None,
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(tag: Hook, _id: u64) {
      if !matches!(tag, Hook::Tick) {
         return;
      }
      if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.ticking, true)) {
         return;
      }
      let _ = options();
      loop {
         sleep(TICK_MS).await;
         account();
         flush(false);
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::Ready => {
            if let Some(me) = current_user() {
               load_for(me);
            }
            STATE.with_borrow_mut(|state| {
               state.voices.clear();
               state.counted_at = now();
            });
            seed(&json, None);
         },
         Hook::Voice => {
            account();
            apply(&json, None);
            if id(&json, "user_id") == current_user() && id(&json, "channel_id").is_none() {
               flush(true);
            }
         },
         Hook::Batch | Hook::Supplemental | Hook::GuildCreate | Hook::CallCreate => {
            account();
            let guild = id(&json, "guild_id");
            seed(&json, guild);
         },
         Hook::Passive => {
            account();
            let guild = id(&json, "guild_id");
            for state in json
               .get("updated_voice_states")
               .map(|list| list.items())
               .unwrap_or_default()
            {
               apply(&state, guild);
            }
            for user in json
               .get("removed_voice_states")
               .map(|list| list.items())
               .unwrap_or_default()
            {
               let Some(user) = user.unsigned() else {
                  continue;
               };
               STATE.with_borrow_mut(|state| {
                  if state.voices.get(&user).is_some_and(|spot| spot.guild == guild) {
                     state.voices.remove(&user);
                  }
               });
            }
         },
         Hook::Section | Hook::Tick => {},
      }
   }

   async fn account_switched(user: u64) {
      account();
      load_for(user);
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(cached_from(&options)));
      invalidate(None);
      toast("Saved");
   }
}
