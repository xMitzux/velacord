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
      now,
   },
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
   ui::{
      current_place,
      place_moved,
   },
};
use velacord_sdk::Event;

const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
const DAY_MS: u64 = 86_400_000;
const LOOK_EVERY_MS: u32 = 2_000;
const REFRESH_EVERY_MS: u64 = 60_000;
const QUIET_GREY: u32 = 0xFF94_9BA4;
const TEXT_LIKE: [u64; 4] = [0, 5, 15, 16];

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Quiet {
   #[choice(value = "7", label = "1 week")]
   Week,
   #[default]
   #[choice(value = "30", label = "30 days")]
   Month,
   #[choice(value = "90", label = "90 days")]
   Quarter,
}

impl Quiet {
   const fn days(self) -> u64 {
      match self {
         Self::Week => 7,
         Self::Month => 30,
         Self::Quarter => 90,
      }
   }
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "quiet",
      title = "Quiet after",
      description = "Mark channels where nobody wrote for at least this long",
      default = Quiet::Month
   )]
   quiet: Quiet,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Watch,
   Created,
}

#[derive(Default)]
struct State {
   rules:      Option<Rules>,
   server:     Option<u64>,
   checked_at: u64,
   days:       u64,
   quiet:      BTreeMap<u64, String>,
   shown:      Vec<(u64, String)>,
   hooks:      Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static ROUND: Counter<u64> = const { Counter::new(0) };
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Text(text) => text.trim().parse().ok(),
      Cell::Integer(number) => u64::try_from(*number).ok(),
      Cell::Blob(bytes) => std::str::from_utf8(bytes).ok()?.trim().parse().ok(),
      _ => None,
   }
}

fn age(days: u64) -> String {
   match days {
      0..14 => format!("💤 {days}d"),
      14..60 => format!("💤 {}w", days / 7),
      60..365 => format!("💤 {}mo", days / 30),
      _ => format!("💤 {}y", days / 365),
   }
}

async fn quiet_channels(server: u64, days: u64) -> BTreeMap<u64, String> {
   let query = "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.type'), \
                json_extract(CAST(v AS TEXT), '$.last_message_id') FROM channels WHERE k > ? AND \
                k < ?";
   let rows = match sql(query.to_owned(), vec![
      format!("{server:020}:"),
      format!("{server:020};"),
   ])
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Warn, &format!("reading channels: {err}"));
         return BTreeMap::new();
      },
   };
   let at = now();
   rows
      .rows
      .iter()
      .filter_map(|row| {
         let channel = cell_id(row.first())?;
         let kind = cell_id(row.get(1))?;
         let last = cell_id(row.get(2))?;
         let silent_days = at.saturating_sub((last >> 22) + DISCORD_EPOCH_MS) / DAY_MS;
         (TEXT_LIKE.contains(&kind) && silent_days >= days).then(|| (channel, age(silent_days)))
      })
      .collect()
}

fn publish() {
   STATE.with_borrow_mut(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      let wanted = state
         .quiet
         .iter()
         .map(|(channel, text)| (*channel, text.clone()))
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
                  color: Some(QUIET_GREY),
               },
            }
         })
         .collect::<Vec<_>>();
      match rules.mark(&marks) {
         Ok(()) => state.shown = wanted,
         Err(err) => write(Level::Warn, &format!("marking quiet channels: {}", err.name())),
      }
   });
}

async fn look() {
   let server = current_place().guild;
   let at = now();
   let (due, days) = STATE.with_borrow(|state| {
      (
         state.server != server || at.saturating_sub(state.checked_at) >= REFRESH_EVERY_MS,
         state.days,
      )
   });
   if !due {
      return;
   }
   STATE.with_borrow_mut(|state| {
      state.server = server;
      state.checked_at = at;
   });
   let quiet = match server {
      Some(server) => quiet_channels(server, days).await,
      None => BTreeMap::new(),
   };
   let still_open = STATE.with_borrow_mut(|state| {
      let same = state.server == server;
      if same {
         state.quiet = quiet;
      }
      same
   });
   if still_open {
      publish();
   }
}

fn woke_up(payload: &Payload) {
   let Some(channel) = payload.channel() else {
      return;
   };
   let removed = STATE.with_borrow_mut(|state| state.quiet.remove(&channel).is_some());
   if removed {
      publish();
   }
}

struct QuietChannels;

#[velacord_sdk::plugin(
   min_velacord: "2026.12.23.1200",
   platform: "desktop",
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Shows how long it has been quiet next to channels in the open server where nobody wrote for a while",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for QuietChannels {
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
      let hooks = subscribe(Hook::Created.into(), Event::MessageCreate.name(), all)
         .inspect_err(|err| write(Level::Warn, &format!("no message events: {err:?}")))
         .ok()
         .into_iter()
         .collect();
      let days = Options::load().quiet.days();
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.hooks = hooks;
         state.days = days;
         state.server = None;
         state.checked_at = 0;
         state.quiet.clear();
         state.shown.clear();
      });
      let round = ROUND.get() + 1;
      ROUND.set(round);
      defer(Hook::Watch.into(), round);
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag != Hook::Watch {
         return;
      }
      while ROUND.get() == id {
         look().await;
         place_moved(LOOK_EVERY_MS).await;
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.days = options.quiet.days();
         state.checked_at = 0;
      });
      look().await;
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      if tag == Hook::Created {
         woke_up(payload);
      }
   }
}
