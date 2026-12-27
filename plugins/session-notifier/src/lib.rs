mod clock;
mod devices;

use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord::plugin::{
   discord::{
      RequestError,
      get,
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
   storage,
   ui::notify,
};

use crate::devices::Device;

const SESSIONS: &str = "/auth/sessions";
const SEEN: &str = "seen:";

const TIMER: u32 = 1;
const SOON: u32 = 2;
const CLIENTS: u32 = 3;
const LOGIN: u32 = 4;

const CLIENTS_CHANGED: &str = "SESSIONS_REPLACE";
const LOGIN_CHANGED: &str = "AUTH_SESSION_CHANGE";

const SHORTEST_MINUTES: f64 = 5.0;
const LONGEST_MINUTES: f64 = 60.0;
const MINUTE_MS: f64 = 60_000.0;
const MOST_KINDS: usize = 200;
const SETTLE_MS: u32 = 3_000;
const NOT_READY_MS: u32 = 60_000;

const TITLE: &str = "A new device signed in to your account";
const ADVICE: &str =
   "If this wasn't you, log it out in Settings, Devices and change your password.";

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "interval",
      title = "Check every (minutes)",
      description = "The time between two looks at your signed-in devices, 5 to 60 minutes",
      default = 20.0
   )]
   interval: f64,
}

impl Options {
   fn pause_ms(&self) -> u32 {
      let minutes = if self.interval.is_finite() {
         self.interval.clamp(SHORTEST_MINUTES, LONGEST_MINUTES)
      } else {
         LONGEST_MINUTES
      };
      (minutes * MINUTE_MS) as u32
   }
}

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Seen {
   #[json(default)]
   ids:   Vec<String>,
   kinds: Option<Vec<String>>,
}

#[derive(Default)]
struct State {
   round:     u64,
   request:   u64,
   checking:  bool,
   clients:   HashSet<String>,
   announced: HashSet<String>,
   listeners: Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn seen_by(account: u64) -> Option<Seen> {
   Seen::parse(&storage::get(&format!("{SEEN}{account}"))?)
}

fn known_kinds(seen: &Seen, devices: &[Device]) -> Vec<String> {
   let mut kinds = seen.kinds.clone().unwrap_or_default();
   for device in devices {
      let kind = device.kind();
      if seen.ids.contains(&device.id) && !kinds.contains(&kind) {
         kinds.push(kind);
      }
   }
   kinds
}

fn compare(account: u64, devices: &[Device]) {
   let before = seen_by(account);
   let mut kinds = before
      .as_ref()
      .map(|seen| known_kinds(seen, devices))
      .unwrap_or_default();
   let mut strangers = Vec::new();
   for device in devices {
      let usual = before.as_ref().is_none_or(|seen| {
         seen.ids.contains(&device.id) || kinds.contains(&device.kind())
      });
      if !usual {
         strangers.push(device);
      }
   }
   for kind in devices.iter().map(Device::kind) {
      if !kinds.contains(&kind) {
         kinds.push(kind);
      }
   }
   let too_many = kinds.len().saturating_sub(MOST_KINDS);
   kinds.drain(..too_many);
   let seen = Seen {
      ids:   devices.iter().map(|device| device.id.clone()).collect(),
      kinds: Some(kinds),
   };
   if let Err(err) = storage::set(&format!("{SEEN}{account}"), &seen.to_json()) {
      write(
         Level::Warn,
         &format!("the known devices can't be saved: {}", err.name()),
      );
   }
   for device in strangers {
      if STATE.with_borrow_mut(|state| state.announced.insert(device.id.clone())) {
         let body = format!("{}. {ADVICE}", device.describe(now()));
         notify(TITLE, Some(&body), true);
      }
   }
}

enum Trouble {
   NotReady,
   Failed(String),
}

impl From<RequestError> for Trouble {
   fn from(err: RequestError) -> Self {
      match err {
         RequestError::NoSessionYet => Self::NotReady,
         RequestError::BadPath | RequestError::Network => Self::Failed(err.name().to_owned()),
      }
   }
}

async fn look() -> Result<(), Trouble> {
   let failed = |reason: &str| Trouble::Failed(reason.to_owned());
   let account = current_user().ok_or(Trouble::NotReady)?;
   let response = get(SESSIONS.to_owned()).await?;
   if response.status != 200 {
      return Err(failed(&format!("Discord answered with status {}", response.status)));
   }
   let devices =
      devices::read(&response.body).ok_or_else(|| failed("Discord's answer can't be read"))?;
   if devices.is_empty() {
      return Err(failed("Discord sent an empty list"));
   }
   if current_user() != Some(account) {
      return Err(Trouble::NotReady);
   }
   compare(account, &devices);
   Ok(())
}

async fn check() -> Result<(), Trouble> {
   if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.checking, true)) {
      return Ok(());
   }
   let looked = look().await;
   STATE.with_borrow_mut(|state| state.checking = false);
   if let Err(Trouble::Failed(reason)) = &looked {
      write(Level::Warn, &format!("the devices weren't checked: {reason}"));
   }
   looked
}

fn restart_timer() {
   let round = STATE.with_borrow_mut(|state| {
      state.round += 1;
      state.round
   });
   defer(TIMER, round);
}

fn check_soon() {
   let request = STATE.with_borrow_mut(|state| {
      state.request += 1;
      state.request
   });
   defer(SOON, request);
}

async fn keep_checking(round: u64) {
   while STATE.with_borrow(|state| state.round == round) {
      let pause = match check().await {
         Err(Trouble::NotReady) => NOT_READY_MS,
         Ok(()) | Err(Trouble::Failed(_)) => Options::load().pause_ms(),
      };
      sleep(pause).await;
   }
}

fn new_client(payload: &Payload) -> bool {
   let clients = payload
      .json()
      .items()
      .iter()
      .filter_map(|client| client.get("session_id")?.text())
      .collect::<HashSet<String>>();
   STATE.with_borrow_mut(|state| {
      let first_look = state.clients.is_empty();
      let new = clients
         .iter()
         .any(|client| !state.clients.contains(client));
      state.clients.extend(clients);
      new && !first_look
   })
}

struct SessionNotifier;

#[velacord_sdk::plugin(
   grants: [discord_read, gateway],
   settings: Options,
   description: "Tells you when your account is used on a kind of device it was never signed in on before",
   warning: "Asks Discord for your signed-in devices every 20 minutes by default and right away when Discord reports a new session, only for the account you have open. Saves their session IDs and the device kinds, without places, on this PC",
   version: "1.3.2",
   author: "Velacord",
)]
impl Plugin for SessionNotifier {
   async fn init() -> Result<(), String> {
      let everywhere = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut listeners = Vec::new();
      for (tag, event) in [(CLIENTS, CLIENTS_CHANGED), (LOGIN, LOGIN_CHANGED)] {
         match subscribe(tag, event, everywhere) {
            Ok(listener) => listeners.push(listener),
            Err(err) => write(Level::Info, &format!("no {event} here: {}", err.name())),
         }
      }
      STATE.with_borrow_mut(|state| state.listeners = listeners);
      restart_timer();
      Ok(())
   }

   async fn deferred(tag: u32, id: u64) {
      if tag == TIMER {
         keep_checking(id).await;
         return;
      }
      sleep(SETTLE_MS).await;
      if STATE.with_borrow(|state| state.request == id)
         && let Err(Trouble::NotReady) = check().await
      {
         write(Level::Info, "Discord isn't ready, the next look at the devices comes later");
      }
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      if tag == LOGIN || new_client(payload) {
         check_soon();
      }
   }

   async fn account_switched(_user: u64) {
      check_soon();
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      restart_timer();
   }
}
