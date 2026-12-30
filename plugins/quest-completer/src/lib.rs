mod quest;
mod window;
mod work;

use quest::Quest;
use velacord_sdk::{
   Spot,
   Tree,
   app,
   commands::{
      Answer,
      Call,
      Slash,
   },
   page::Page,
   presence,
   rest::{
      self,
      Method,
      Request,
      Route,
      Target,
   },
   screen,
   stay,
   store,
   view::Touch,
};

const ACCOUNT: &str = "account";
const NOT_READY_MS: u32 = 5_000;
const STOPPED: &str = "Stopped";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Command,
   Accepted,
   Window,
   Switch,
   Look,
   Work,
}

velacord_sdk::options! {
   auto = switch(on),
      "Start by itself",
      "Goes on when Discord starts, but only on the account you started it with";

   notify = switch(on),
      "Tell me when a quest is done",
      "So you know when to claim the reward in Discord";

   video = switch(on),
      "Video quests",
      "Tells Discord bit by bit that the video was watched";

   activity = switch(on),
      "Activity quests",
      "Tells Discord that you are playing the activity";

   desktop = switch(on),
      "Game quests",
      "Shows the game on your profile as if you were playing it. Discord doesn't always count this";

   pauses = switch(on),
      "Random pauses",
      "Waits a little longer between the steps. Slower, and Discord can still notice it";
}

struct Rest {
   id:     String,
   until:  u64,
   failed: bool,
}

#[derive(Default)]
struct State {
   page:    Option<Page>,
   quests:  Vec<Quest>,
   resting: Vec<Rest>,
   status:  String,
   seen:    u64,
   place:   Option<u64>,
   busy:    Option<String>,
}

velacord_sdk::memory! {
   STATE: State;
   ON: Cell<bool>;
   ROUND: Cell<u64>;
}

#[derive(Clone, Copy)]
struct Run {
   round: u64,
   me:    u64,
}

impl Run {
   fn goes_on(self) -> bool {
      is_the_open_one(self.round) && app::me() == Some(self.me)
   }
}

fn is_the_open_one(round: u64) -> bool {
   ON.get() && ROUND.get() == round
}

fn chosen() -> Option<u64> {
   store::load::<String>(ACCOUNT)?.parse().ok()
}

fn is_running() -> bool {
   ON.get() && app::me().is_some_and(|me| chosen() == Some(me))
}

fn tell(status: &str) {
   STATE.with_borrow_mut(|state| status.clone_into(&mut state.status));
   window::redraw();
}

fn wake() {
   STATE.with_borrow_mut(|state| state.busy = None);
   let round = ROUND.get() + 1;
   ROUND.set(round);
   app::later(Hook::Work, round);
}

async fn work(round: u64) {
   while is_the_open_one(round) {
      let Some(me) = app::me() else {
         app::sleep(NOT_READY_MS).await;
         continue;
      };
      let account = chosen();
      if account.is_some_and(|account| account != me) {
         tell("Not running on this account. Press Start if you want that.");
         return;
      }
      if account.is_none() && !store::keep(ACCOUNT, &me.to_string()) {
         tell("This PC couldn't save which account to use, so nothing was started.");
         return;
      }
      tell("Looking for quests");
      work::go(Run { round, me }).await;
      return;
   }
}

fn begin() {
   let Some(me) = app::me() else {
      screen::toast("Discord isn't ready yet. Try again in a moment.");
      return;
   };
   if store::keep(ACCOUNT, &me.to_string()) {
      ON.set(true);
      wake();
   }
}

async fn look() {
   if let Some(me) = app::me()
      && STATE.with_borrow(|state| state.busy.is_some())
   {
      let round = ROUND.get();
      work::look(Run { round, me }).await;
   } else {
      wake();
   }
}

async fn end() {
   ON.set(false);
   STATE.with_borrow_mut(|state| state.busy = None);
   tell(STOPPED);
   presence::clear().await;
}

struct QuestCompleter;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Does the quests you accepted for you: videos, activities and games. /questcomplete shows the progress",
   warning: "During a game quest, everyone sees that game on your profile. Saves the account's ID on this PC",
   risk: "Discord doesn't allow this and can take quests away or suspend the account. Don't use one you want to keep.",
   version: "0.2.1",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for QuestCompleter {
   async fn start() -> Result<(), String> {
      Slash::new(
         "questcomplete",
         "See and stop what Quest Completer is doing",
      )
      .offer(Hook::Command);
      let quests = Route::to(Target::Path("/quests/".to_owned())).only(Method::Post);
      stay(rest::follow(Hook::Accepted, &quests));
      tell(STOPPED);
      if Options::load().auto {
         ON.set(true);
         wake();
      }
      Ok(())
   }

   async fn later(tag: Hook, about: u64) {
      if tag == Hook::Work {
         work(about).await;
      }
   }

   async fn stop() {
      ON.set(false);
      presence::clear().await;
   }

   async fn account(_me: u64) {
      STATE.with_borrow_mut(|state| {
         state.quests.clear();
         state.resting.clear();
         state.seen = 0;
         state.place = None;
      });
      if ON.get() {
         presence::clear().await;
         wake();
      }
      window::redraw();
   }

   async fn answered(_tag: Hook, request: Request, status: u16, _body: &Tree) {
      let accepted = request.path.ends_with("/enroll") && matches!(status, 200..300);
      if accepted && ON.get() {
         look().await;
      }
   }

   async fn run(_tag: Hook, _call: Call) -> Answer {
      window::open();
      Answer::Nothing
   }

   async fn touched(tag: Hook, touch: Touch, _spot: Spot) {
      match (tag, touch) {
         (Hook::Window, Touch::Closed) => window::close(),
         (Hook::Switch, Touch::Pressed) if is_running() => end().await,
         (Hook::Switch, Touch::Pressed) => begin(),
         (Hook::Look, Touch::Pressed) if is_running() => look().await,
         _ => {},
      }
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      window::redraw();
   }
}
