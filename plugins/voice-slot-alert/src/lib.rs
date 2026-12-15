mod cache;
mod voice;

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
      now,
   },
   log::{
      Level,
      write,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      add_menu_action,
      notify,
      toast,
   },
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
   hooks:   Vec<Subscription>,
   menus:   Vec<Action>,
   limits:  HashMap<u64, usize>,
   watches: HashMap<u64, Watch>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

async fn learn_limits() {
   let found = cache::rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.user_limit') FROM channels \
       WHERE json_extract(CAST(v AS TEXT), '$.type') IN (2, 13) \
       AND json_extract(CAST(v AS TEXT), '$.user_limit') > 0",
      Vec::new(),
   )
   .await
   .iter()
   .filter_map(|row| {
      let channel = cache::cell_text(row.first())?.rsplit(':').next()?.parse::<u64>().ok()?;
      let limit = cache::cell_text(row.get(1))?.parse::<usize>().ok()?;
      Some((channel, limit))
   })
   .collect::<HashMap<_, _>>();
   STATE.with_borrow_mut(|state| state.limits.extend(found));
}

fn learn_channel(payload: &Payload) {
   let json = payload.json();
   let Some(channel) = cache::id(&json, "id") else {
      return;
   };
   cache::forget_channel(channel);
   let limit = json
      .get("user_limit")
      .and_then(|limit| limit.unsigned())
      .and_then(|limit| usize::try_from(limit).ok())
      .unwrap_or(0);
   STATE.with_borrow_mut(|state| {
      if payload.event() == "CHANNEL_DELETE" || limit == 0 {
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
      toast("This voice channel has no user limit");
      return;
   };
   let inside = voice::count_in(channel);
   let place = cache::place_label(channel, None).await;
   if inside < limit {
      toast(&format!("There is room in {place} right now ({inside} of {limit})"));
      return;
   }
   let info = cache::channel_info(channel).await;
   let added = STATE.with_borrow_mut(|state| {
      state.watches.retain(|_, watch| watch.until > now());
      if state.watches.len() >= WATCH_LIMIT && !state.watches.contains_key(&channel) {
         return false;
      }
      state.watches.insert(channel, Watch {
         guild: info.guild,
         limit,
         until: now() + WATCH_FOR_MS,
      });
      true
   });
   if added {
      toast(&format!("I'll tell you when a spot opens in {place}"));
   } else {
      toast("You are already waiting for 10 channels. Stop one first");
   }
}

async fn check(channel: u64) {
   let at = now();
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
   if inside.len() >= watch.limit || inside.iter().any(|(user, _)| Some(*user) == current_user()) {
      if inside.iter().any(|(user, _)| Some(*user) == current_user()) {
         STATE.with_borrow_mut(|state| state.watches.remove(&channel));
      }
      return;
   }
   STATE.with_borrow_mut(|state| state.watches.remove(&channel));
   let place = cache::place_label(channel, watch.guild).await;
   notify(
      "A spot opened in voice",
      Some(&format!("{place} has room now ({} of {}). Be quick before it fills up again.", inside.len(), watch.limit)),
      false,
   );
}

fn menu_row(label: &str) -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Mana("Bell".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    Vec::new(),
   }
}

struct VoiceSlotAlert;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Adds a Tell me when there is room row to full voice channels and notifies you as soon as a spot opens",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoiceSlotAlert {
   async fn init() -> Result<(), String> {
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
      for event in ["CHANNEL_CREATE", "CHANNEL_UPDATE", "CHANNEL_DELETE"] {
         if let Ok(hook) = subscribe(HOOK_CHANNELS, event, all) {
            hooks.push(hook);
         }
      }
      let mut menus = Vec::new();
      for (tag, label) in [(MENU_WAIT, "Tell me when there is room"), (MENU_STOP, "Stop waiting for room")] {
         match add_menu_action(tag, MenuTarget::Channel, &menu_row(label)) {
            Ok(action) => menus.push(action),
            Err(err) => write(Level::Info, &format!("no channel menu row: {}", err.name())),
         }
      }
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.menus = menus;
      });
      learn_limits().await;
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      if tag == HOOK_CHANNELS {
         learn_channel(payload);
         return;
      }
      let changes = voice::handle(&payload.event(), &payload.json());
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

   fn menu_action_visible(tag: u32, _target: MenuTarget, id: u64) -> bool {
      STATE.with_borrow(|state| match tag {
         MENU_WAIT => state
            .limits
            .get(&id)
            .is_some_and(|limit| !state.watches.contains_key(&id) && voice::count_in(id) >= *limit),
         MENU_STOP => state.watches.contains_key(&id),
         _ => false,
      })
   }

   async fn menu_action(tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      match tag {
         MENU_WAIT => wait_for(id).await,
         MENU_STOP => {
            STATE.with_borrow_mut(|state| state.watches.remove(&id));
            toast("Stopped waiting for room");
         },
         _ => {},
      }
   }
}
