use std::{
   cell::{
      Cell as Counter,
      RefCell,
   },
   collections::BTreeMap,
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      defer,
      sleep,
   },
   json::Value,
   lists::{
      Mark,
      Marked,
      Rules,
      SideList,
      abilities,
      rules_for,
   },
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
};
use velacord_sdk::Event;

const SETTLE_MS: u32 = 3_000;
const MOST_MARKS: usize = 5_000;
const SNAIL_GREY: u32 = 0xFFB5_BAC1;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Ready,
   ServerArrived,
   ChannelCreated,
   ChannelChanged,
   ChannelDeleted,
   Reload,
}

#[derive(Default)]
struct State {
   delays: BTreeMap<u64, u64>,
   rules:  Option<Rules>,
   shown:  Vec<(u64, String)>,
   hooks:  Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static PENDING: Counter<u64> = const { Counter::new(0) };
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Text(text) => text.trim().parse().ok(),
      Cell::Integer(number) => u64::try_from(*number).ok(),
      Cell::Blob(bytes) => std::str::from_utf8(bytes).ok()?.trim().parse().ok(),
      _ => None,
   }
}

fn id_of(value: &Value) -> Option<u64> {
   value
      .text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.unsigned())
}

fn snail(seconds: u64) -> String {
   let (hours, minutes, rest) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
   match (hours, minutes, rest) {
      (0, 0, rest) => format!("🐌 {rest}s"),
      (0, minutes, 0) => format!("🐌 {minutes}m"),
      (0, minutes, rest) => format!("🐌 {minutes}m {rest}s"),
      (hours, 0, _) => format!("🐌 {hours}h"),
      (hours, minutes, _) => format!("🐌 {hours}h {minutes}m"),
   }
}

async fn slow_channels() -> Option<BTreeMap<u64, u64>> {
   let query = "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.rate_limit_per_user') \
                FROM channels WHERE json_extract(CAST(v AS TEXT), '$.rate_limit_per_user') > 0";
   match sql(query.to_owned(), Vec::new()).await {
      Ok(rows) => {
         Some(
            rows
               .rows
               .iter()
               .filter_map(|row| Some((cell_id(row.first())?, cell_id(row.get(1))?)))
               .filter(|(_, delay)| *delay > 0)
               .collect(),
         )
      },
      Err(err) => {
         write(Level::Warn, &format!("reading channels: {err}"));
         None
      },
   }
}

fn publish() {
   STATE.with_borrow_mut(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      let wanted = state
         .delays
         .iter()
         .take(MOST_MARKS)
         .map(|(channel, delay)| (*channel, snail(*delay)))
         .collect::<Vec<_>>();
      if wanted == state.shown {
         return;
      }
      let marks = wanted
         .iter()
         .map(|(channel, text)| {
            Marked {
               id:   *channel,
               mark: Mark {
                  text:  text.clone(),
                  color: Some(SNAIL_GREY),
               },
            }
         })
         .collect::<Vec<_>>();
      match rules.mark(&marks) {
         Ok(()) => state.shown = wanted,
         Err(err) => write(Level::Warn, &format!("marking slow channels: {}", err.name())),
      }
   });
}

async fn reload() {
   let Some(delays) = slow_channels().await else {
      return;
   };
   STATE.with_borrow_mut(|state| state.delays = delays);
   publish();
}

fn reload_soon() {
   let id = PENDING.get() + 1;
   PENDING.set(id);
   defer(Hook::Reload.into(), id);
}

fn channel_changed(payload: &Payload, deleted: bool) {
   let json = payload.json();
   let Some(channel) = json.get("id").as_ref().and_then(id_of) else {
      return;
   };
   let delay = json
      .get("rate_limit_per_user")
      .and_then(|delay| delay.unsigned())
      .unwrap_or(0);
   STATE.with_borrow_mut(|state| {
      if deleted || delay == 0 {
         state.delays.remove(&channel);
      } else {
         state.delays.insert(channel, delay);
      }
   });
   publish();
}

struct SlowmodeMarks;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [gateway],
   tags: Hook,
   description: "Shows a snail and the wait time next to channels that have slow mode",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SlowmodeMarks {
   async fn init() -> Result<(), String> {
      if !abilities(SideList::Channels).mark {
         write(Level::Info, "this Discord build cannot label the channel list");
         return Ok(());
      }
      let list_rules = rules_for(SideList::Channels).map_err(|err| err.name().to_owned())?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = [
         (Hook::Ready, Event::Ready),
         (Hook::ServerArrived, Event::GuildCreate),
         (Hook::ChannelCreated, Event::ChannelCreate),
         (Hook::ChannelChanged, Event::ChannelUpdate),
         (Hook::ChannelDeleted, Event::ChannelDelete),
      ]
      .into_iter()
      .filter_map(|(hook, event)| {
         subscribe(hook.into(), event.name(), all)
            .inspect_err(|err| write(Level::Warn, &format!("no {} events: {err:?}", event.name())))
            .ok()
      })
      .collect();
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.hooks = hooks;
         state.shown.clear();
      });
      reload().await;
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag != Hook::Reload {
         return;
      }
      sleep(SETTLE_MS).await;
      if PENDING.get() == id {
         reload().await;
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Ready | Hook::ServerArrived => reload_soon(),
         Hook::ChannelCreated | Hook::ChannelChanged => channel_changed(payload, false),
         Hook::ChannelDeleted => channel_changed(payload, true),
         Hook::Reload => {},
      }
   }
}
