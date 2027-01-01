use velacord_sdk::{
   Spot,
   Trouble,
   app,
   events,
   events::Heard,
   friends,
   past,
   screen,
   screen::{
      Shown,
      Slot,
   },
   view,
   view::{
      Button,
      ButtonLook,
      Node,
      Part,
   },
};

const FRIENDS: u32 = 1;
const SERVERS: u32 = 2;
const PRESENCE: u32 = 3;
const RECOUNT: u32 = 4;

const RECOUNT_MS: u32 = 30_000;

velacord_sdk::options! {
   mode = one_of Mode {
      *Friends "Online friends",
      Servers "Servers",
      Both "Friends online and your servers",
   },
      "Above the servers",
      "The number under Home: friends who are online, servers you are in, or both. A click on a number counts again";
}

struct Counter {
   node:     Node,
   label:    String,
   _mounted: Shown,
}

impl Counter {
   fn show(tag: u32, label: String) -> Result<Self, Trouble> {
      let node = Node::new(tag, &face(&label))?;
      let mounted = screen::place(Slot::ServerList, &node)?;
      Ok(Self {
         node,
         label,
         _mounted: mounted,
      })
   }

   fn relabel(&mut self, label: String) {
      if self.label == label {
         return;
      }
      match self.node.change(&face(&label)) {
         Ok(()) => self.label = label,
         Err(err) => {
            app::warn(&format!(
               "the number under Home can't change: {}",
               err.name()
            ));
         },
      }
   }
}

#[derive(Default)]
struct State {
   servers:        Option<usize>,
   friend_counter: Option<Counter>,
   server_counter: Option<Counter>,
   round:          u64,
}

impl State {
   fn servers_label(&self) -> String {
      self
         .servers
         .map_or_else(|| "? srv".to_owned(), |count| format!("{count} srv"))
   }

   fn relabel(&mut self) {
      let (friends, servers) = (words_for_friends(), self.servers_label());
      if let Some(counter) = &mut self.friend_counter {
         counter.relabel(friends);
      }
      if let Some(counter) = &mut self.server_counter {
         counter.relabel(servers);
      }
   }
}

velacord_sdk::memory! {
   STATE: State;
}

fn words_for_friends() -> String {
   let everyone = friends::everyone();
   let online = everyone
      .iter()
      .filter(|(user, presence)| friends::is_friend(*user) && presence.online())
      .count();
   if online == 0 && !friends::seeded() {
      "? on".to_owned()
   } else {
      format!("{online} on")
   }
}

fn face(label: &str) -> Part {
   Part::from(Button::new(label, ButtonLook::Bare))
}

fn place_counters(mode: Mode) -> Result<(), Trouble> {
   STATE.with_borrow_mut(|state| {
      state.friend_counter = None;
      state.server_counter = None;
      if mode != Mode::Servers {
         state.friend_counter = Some(Counter::show(FRIENDS, words_for_friends())?);
      }
      if mode != Mode::Friends {
         state.server_counter = Some(Counter::show(SERVERS, state.servers_label())?);
      }
      state.round += 1;
      app::later(RECOUNT, state.round);
      Ok(())
   })
}

async fn count_friends() {
   friends::switched().await;
   STATE.with_borrow_mut(State::relabel);
}

async fn servers_counted() {
   match past::ask("SELECT k FROM guilds", Vec::new()).await {
      Ok(found) => {
         STATE.with_borrow_mut(|state| {
            state.servers = Some(found.rows.len());
            state.relabel();
         });
      },
      Err(err) => app::warn(&format!("Discord's saved data can't be read: {err}")),
   }
}

struct ServerListIndicators;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Shows a small number under Home in the server list: how many friends are online, how many servers you are in, or both (desktop app)",
   version: "1.0.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ServerListIndicators {
   async fn start() -> Result<(), String> {
      friends::load().await;
      place_counters(Options::load().mode).map_err(|err| {
         format!(
            "There is no room under Home in this Discord version: {}",
            err.name()
         )
      })?;
      if !events::watch(friends::EVENTS.map(|event| (PRESENCE, event))) {
         return Err("This Discord version doesn't share who is online with plugins".to_owned());
      }
      Ok(())
   }

   async fn touched(tag: u32, event: view::Touch, _place: Spot) {
      if !matches!(event, view::Touch::Pressed) {
         return;
      }
      if tag == FRIENDS {
         count_friends().await;
      } else {
         servers_counted().await;
      }
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let seen = friends::handle(&payload.name, payload);
      if payload.name != "PRESENCE_UPDATE" || !seen.is_empty() {
         STATE.with_borrow_mut(State::relabel);
      }
   }

   async fn later(_tag: u32, round: u64) {
      while STATE.with_borrow(|state| state.round == round && state.server_counter.is_some()) {
         servers_counted().await;
         app::sleep(RECOUNT_MS).await;
      }
   }

   async fn account(_user: u64) {
      count_friends().await;
      servers_counted().await;
   }

   async fn changed(_key: OptionsKey, options: Options) {
      if let Err(err) = place_counters(options.mode) {
         app::warn(&format!(
            "the numbers under Home can't be shown: {}",
            err.name()
         ));
      }
   }
}
