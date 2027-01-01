use std::collections::HashMap;

use velacord_sdk::{
   Hold,
   app,
   events,
   events::Heard,
   menus,
   menus::{
      On,
      Row,
   },
   names,
   past,
   screen,
   screen::Note,
   voice,
};

const HOOK_VOICE: u32 = 1;
const HOOK_CHANNELS: u32 = 2;
const MENU_WAIT: u32 = 3;
const MENU_STOP: u32 = 4;
const WATCH_LIMIT: usize = 10;
const WATCH_FOR_MS: u64 = 3 * 3_600_000;

#[derive(Clone, Copy)]
struct Watch {
   guild: Option<u64>,
   limit: usize,
   until: u64,
}

#[derive(Default)]
struct State {
   limits:  HashMap<u64, usize>,
   watches: HashMap<u64, Watch>,
}

velacord_sdk::memory! {
   STATE: State;
}

async fn learn_limits() {
   let found = past::rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.user_limit') FROM channels \
       WHERE json_extract(CAST(v AS TEXT), '$.type') IN (2, 13) \
       AND json_extract(CAST(v AS TEXT), '$.user_limit') > 0",
      Vec::new(),
   )
   .await
   .iter()
   .filter_map(|row| {
      let channel = row.text(0)?.rsplit(':').next()?.parse::<u64>().ok()?;
      let limit = row.number::<usize>(1)?;
      Some((channel, limit))
   })
   .collect::<HashMap<_, _>>();
   STATE.with_borrow_mut(|state| state.limits.extend(found));
}

fn learn_channel(payload: &Heard) {
   let json = payload;
   let Some(channel) = json.id("id") else {
      return;
   };
   names::forget_channel(channel);
   let limit = json
      .id("user_limit")
      .and_then(|limit| usize::try_from(limit).ok())
      .unwrap_or(0);
   STATE.with_borrow_mut(|state| {
      if payload.name.clone() == "CHANNEL_DELETE" || limit == 0 {
         state.limits.remove(&channel);
         state.watches.remove(&channel);
      } else {
         state.limits.insert(channel, limit);
         if let Some(watch) = state.watches.get_mut(&channel) {
            watch.limit = limit;
         }
      }
   });
}

async fn wait_for(channel: u64) {
   let Some(limit) = STATE.with_borrow(|state| state.limits.get(&channel).copied()) else {
      screen::toast("This voice channel has no user limit");
      return;
   };
   let inside = voice::count_in(channel);
   let place = names::place(channel, None).await;
   if inside < limit {
      screen::toast(&format!(
         "There is room in {place} right now ({inside} of {limit})"
      ));
      return;
   }
   let info = names::channel(channel).await;
   let added = STATE.with_borrow_mut(|state| {
      state.watches.retain(|_, watch| watch.until > app::clock());
      if state.watches.len() >= WATCH_LIMIT && !state.watches.contains_key(&channel) {
         return false;
      }
      state.watches.insert(channel, Watch {
         guild: info.guild,
         limit,
         until: app::clock() + WATCH_FOR_MS,
      });
      true
   });
   if added {
      screen::toast(&format!("I'll tell you when a spot opens in {place}"));
   } else {
      screen::toast("You are already waiting for 10 channels. Stop one first");
   }
}

async fn check(channel: u64) {
   let at = app::clock();
   let watch = STATE.with_borrow_mut(|state| {
      let watch = *state.watches.get(&channel)?;
      if watch.until <= at {
         state.watches.remove(&channel);
         return None;
      }
      Some(watch)
   });
   let Some(watch) = watch else {
      return;
   };
   let inside = voice::in_channel(channel);
   if inside.len() >= watch.limit || inside.iter().any(|(user, _)| Some(*user) == app::me()) {
      if inside.iter().any(|(user, _)| Some(*user) == app::me()) {
         STATE.with_borrow_mut(|state| state.watches.remove(&channel));
      }
      return;
   }
   STATE.with_borrow_mut(|state| state.watches.remove(&channel));
   let place = names::place(channel, watch.guild).await;
   screen::notify(&Note::new(
      "A spot opened in voice",
      &format!(
         "{place} has room now ({} of {}). Be quick before it fills up again.",
         inside.len(),
         watch.limit
      ),
   ));
}

fn row_for_menu(label: &str) -> Row {
   Row::new(label, "Bell").asking()
}

struct VoiceSlotAlert;

#[velacord_sdk::plugin(
   description: "Adds a Tell me when there is room row to full voice channels and notifies you as soon as a spot opens",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoiceSlotAlert {
   async fn start() -> Result<(), String> {
      if !events::watch(voice::EVENTS.map(|event| (HOOK_VOICE, event))) {
         return Err("This Discord version doesn't share voice updates with plugins".to_owned());
      }
      events::watch([
         (HOOK_CHANNELS, "CHANNEL_CREATE"),
         (HOOK_CHANNELS, "CHANNEL_UPDATE"),
         (HOOK_CHANNELS, "CHANNEL_DELETE"),
      ]);
      for (tag, label) in [
         (MENU_WAIT, "Tell me when there is room"),
         (MENU_STOP, "Stop waiting for room"),
      ] {
         menus::add(tag, On::Channel, &row_for_menu(label))
            .offer("the menu of channels stays without its row");
      }
      learn_limits().await;
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      if tag == HOOK_CHANNELS {
         learn_channel(payload);
         return;
      }
      let changes = voice::handle(&payload.name, payload);
      let mut left = Vec::new();
      for change in changes {
         if let Some(channel) = change.left()
            && !change.seeding
            && !left.contains(&channel)
         {
            left.push(channel);
         }
      }
      for channel in left {
         check(channel).await;
      }
   }

   fn row_fits(tag: u32, _target: On, id: u64) -> bool {
      STATE.with_borrow(|state| {
         match tag {
            MENU_WAIT => {
               state.limits.get(&id).is_some_and(|limit| {
                  !state.watches.contains_key(&id) && voice::count_in(id) >= *limit
               })
            },
            MENU_STOP => state.watches.contains_key(&id),
            _ => false,
         }
      })
   }

   async fn row_chosen(tag: u32, _child: Option<u32>, _target: On, id: u64) {
      match tag {
         MENU_WAIT => wait_for(id).await,
         MENU_STOP => {
            STATE.with_borrow_mut(|state| state.watches.remove(&id));
            screen::toast("Stopped waiting for room");
         },
         _ => {},
      }
   }
}
