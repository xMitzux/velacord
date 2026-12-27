use std::{
   sync::{
      Arc,
      Mutex,
      MutexGuard,
      atomic::{
         AtomicU64,
         Ordering,
      },
      mpsc::{
         self,
         RecvTimeoutError,
      },
   },
   thread,
   time::Duration,
};

use super::{
   code::Print,
   host,
};
use crate::{
   Control,
   Header,
   PluginInfo,
   PluginState,
   wasm::{
      Shared,
      lock,
      media,
      session::{
         Live,
         Session,
         exec,
      },
      settings::setting_of,
      ui,
   },
};

const PAUSES: [Duration; 3] = [
   Duration::from_secs(1),
   Duration::from_secs(5),
   Duration::from_secs(30),
];
const TIDYING_MAY_TAKE: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Attempt {
   number:  u64,
   crashes: usize,
}

impl Attempt {
   fn after(crashes: usize) -> Self {
      static MADE: AtomicU64 = AtomicU64::new(0);
      Self {
         number: MADE.fetch_add(1, Ordering::Relaxed),
         crashes,
      }
   }
}

enum State {
   Foreign {
      wanted: bool,
   },
   Off,
   Starting(Attempt),
   On {
      session: Arc<Session>,
      crashes: usize,
   },
   Pausing(Attempt),
   Failed(String),
}

pub(super) enum First {
   Foreign,
   Off,
   Starts,
}

pub(crate) struct Plugin {
   pub(super) shared: Arc<Shared>,
   pub(super) print:  Print,
   pub(super) header: Header,
   state:             Mutex<State>,
}

impl Plugin {
   pub(super) fn new(
      shared: Shared,
      print: Print,
      header: Header,
      first: First,
      wanted: bool,
   ) -> (Self, Attempt) {
      let attempt = Attempt::after(0);
      let state = match first {
         First::Foreign => State::Foreign { wanted },
         First::Off => State::Off,
         First::Starts => State::Starting(attempt),
      };
      let plugin = Self {
         shared: Arc::new(shared),
         print,
         header,
         state: Mutex::new(state),
      };
      (plugin, attempt)
   }

   pub(super) fn session(&self) -> Option<Arc<Session>> {
      if let State::On { session, .. } = &*lock(&self.state) {
         Some(Arc::clone(session))
      } else {
         None
      }
   }

   pub(super) fn wanted(&self) -> bool {
      match *lock(&self.state) {
         State::Foreign { wanted } => wanted,
         State::Off => false,
         State::Starting(_) | State::On { .. } | State::Pausing(_) | State::Failed(_) => true,
      }
   }

   fn leave(&self, mut state: MutexGuard<'_, State>, next: State) {
      let before = std::mem::replace(&mut *state, next);
      drop(state);
      if let State::On { session, .. } = before {
         session.close();
      }
      crate::native::unload(&self.shared.name);
   }

   fn end(&self, state: MutexGuard<'_, State>, next: State) {
      self.leave(state, next);
      let name = &self.shared.name;
      media::plugin_stopped(name);
      ui::plugin_stopped(name);
   }

   pub(super) fn stop(&self) {
      self.end(lock(&self.state), State::Off);
   }

   pub(super) fn turn_on(&self) -> Option<Attempt> {
      let mut state = lock(&self.state);
      let attempt = matches!(*state, State::Off | State::Failed(_)).then(|| Attempt::after(0))?;
      *state = State::Starting(attempt);
      Some(attempt)
   }

   pub(super) fn start_over(&self) -> Option<Attempt> {
      let state = lock(&self.state);
      if matches!(*state, State::Off | State::Foreign { .. }) {
         return None;
      }
      let attempt = Attempt::after(0);
      self.leave(state, State::Starting(attempt));
      Some(attempt)
   }

   pub(super) fn started(&self, attempt: Attempt, session: &Arc<Session>, live: Live) -> bool {
      let mut state = lock(&self.state);
      let expected = matches!(*state, State::Starting(now) if now == attempt);
      if expected {
         session.start(live);
         *state = State::On {
            session: Arc::clone(session),
            crashes: attempt.crashes,
         };
      }
      drop(state);
      expected
   }

   pub(super) fn did_not_start(&self, attempt: Attempt, why: String) {
      let mut state = lock(&self.state);
      if matches!(*state, State::Starting(now) if now == attempt) {
         log::error!("[{}] {why}", self.shared.name);
         *state = State::Failed(why);
      }
   }

   fn running(&self, session: &Arc<Session>) -> Option<(MutexGuard<'_, State>, usize)> {
      let state = lock(&self.state);
      let crashes = match &*state {
         State::On {
            session: now,
            crashes,
         } if Arc::ptr_eq(now, session) => *crashes,
         _ => return None,
      };
      Some((state, crashes))
   }

   pub(crate) fn failed_by(&self, session: &Arc<Session>, why: String) {
      if let Some((state, _)) = self.running(session) {
         log::error!("[{}] {why}", self.shared.name);
         self.end(state, State::Failed(why));
      }
   }

   pub(crate) fn trapped_in(self: &Arc<Self>, session: &Arc<Session>, trap: &wasmtime::Error) {
      let Some((state, crashes)) = self.running(session) else {
         return;
      };
      let name = &self.shared.name;
      let pause = PAUSES.get(crashes);
      let crashes = crashes + 1;
      let Some(&pause) = pause else {
         log::error!("[{name}] turned off after trapping {crashes} times: {trap:#}");
         self.end(
            state,
            State::Failed(format!("trapped {crashes} times, last: {trap:#}")),
         );
         return;
      };
      log::error!("[{name}] trapped, restarting in {pause:?}: {trap:#}");
      let attempt = Attempt::after(crashes);
      self.leave(state, State::Pausing(attempt));
      if let Some(exec) = exec() {
         let plugin = Arc::downgrade(self);
         exec.after(
            pause,
            Box::new(move || {
               if let Some(plugin) = plugin.upgrade() {
                  plugin.try_again(attempt);
               }
            }),
         );
      }
   }

   fn pause_over(&self, attempt: Attempt) -> bool {
      let mut state = lock(&self.state);
      let expected = matches!(*state, State::Pausing(now) if now == attempt);
      if expected {
         *state = State::Starting(attempt);
      }
      expected
   }

   fn try_again(self: Arc<Self>, attempt: Attempt) {
      let Some(host) = host().filter(|_| self.pause_over(attempt)) else {
         return;
      };
      let plugin = Arc::clone(&self);
      let restart = thread::Builder::new().name("velacord-wasm-restart".to_owned());
      if let Err(err) = restart.spawn(move || host.start_again(&plugin, attempt)) {
         self.did_not_start(attempt, format!("no restart thread: {err}"));
      }
   }

   pub(super) fn let_tidy_up(&self) {
      let Some(session) = self.session().filter(|session| session.wants_to_tidy_up()) else {
         return;
      };
      let (tidying, tidied) = mpsc::channel::<()>();
      session.run(Box::new(move |accessor, exports| {
         Box::pin(async move {
            let _until_it_is_done = tidying;
            match &exports.stopping {
               Some(handler) => handler.call_stopping(accessor).await,
               None => Ok(()),
            }
         })
      }));
      if tidied.recv_timeout(TIDYING_MAY_TAKE) == Err(RecvTimeoutError::Timeout) {
         log::warn!("[{}] did not finish tidying up in time", self.shared.name);
      }
   }

   fn shown_state(&self) -> PluginState {
      match &*lock(&self.state) {
         State::Foreign { wanted } => PluginState::Unsupported { requested: *wanted },
         State::Failed(why) => PluginState::Failed(why.clone()),
         State::Off => PluginState::Off,
         State::Starting(_) | State::On { .. } | State::Pausing(_) => PluginState::On,
      }
   }

   pub(super) fn info(&self) -> PluginInfo {
      let shared = &self.shared;
      let settings = {
         let (specs, chosen) = (lock(&shared.specs), lock(&shared.chosen));
         let id_lists = lock(&shared.id_lists);
         let settings = specs.iter().map(|spec| {
            let mut setting = setting_of(spec, chosen.get(&spec.key));
            if let Control::Text(_) = setting.control {
               setting.ids = id_lists.get(&spec.key).copied();
            }
            setting
         });
         settings.collect()
      };
      PluginInfo {
         name: shared.name.clone(),
         header: self.header.clone(),
         state: self.shown_state(),
         permissions: shared.permissions.declared(),
         installed: true,
         settings,
      }
   }
}

#[cfg(test)]
mod tests {
   use std::sync::Weak;

   use super::*;

   fn plugin(name: &str, first: First) -> (Arc<Plugin>, Attempt) {
      let (plugin, attempt) = Plugin::new(
         Shared::for_tests(name),
         Print::of(b""),
         Header::default(),
         first,
         true,
      );
      (Arc::new(plugin), attempt)
   }

   #[test]
   fn an_old_attempt_changes_nothing() {
      let (plugin, first) = plugin("attempts", First::Starts);
      assert!(plugin.turn_on().is_none(), "it is starting already");
      let second = plugin.start_over().unwrap();
      assert_ne!(first, second);
      plugin.did_not_start(first, "late".to_owned());
      assert!(plugin.shown_state().is_on());
      plugin.did_not_start(second, "broken".to_owned());
      assert!(matches!(plugin.shown_state(), PluginState::Failed(why) if why == "broken"));
      assert!(plugin.wanted() && plugin.turn_on().is_some());
      plugin.stop();
      assert!(!plugin.wanted() && plugin.start_over().is_none());
   }

   #[test]
   fn a_pause_ends_only_for_the_attempt_that_waits() {
      let (plugin, attempt) = plugin("pauses", First::Off);
      *lock(&plugin.state) = State::Pausing(attempt);
      assert!(!plugin.pause_over(Attempt::after(1)));
      assert!(plugin.pause_over(attempt));
      assert!(!plugin.pause_over(attempt));
   }

   #[test]
   fn crashes_add_up_until_the_plugin_stays_off() {
      let (plugin, _) = plugin("crashes", First::Off);
      let trap = wasmtime::Error::msg("boom");
      let session = |crashes| {
         let session = Arc::new(Session::new(Arc::clone(&plugin.shared), Weak::new()));
         *lock(&plugin.state) = State::On {
            session: Arc::clone(&session),
            crashes,
         };
         session
      };
      for crashes in 0..PAUSES.len() {
         let session = session(crashes);
         plugin.trapped_in(&session, &trap);
         assert!(
            matches!(*lock(&plugin.state), State::Pausing(next) if next.crashes == crashes + 1)
         );
         plugin.trapped_in(&session, &trap);
         assert!(
            plugin.shown_state().is_on(),
            "the old session does not count twice"
         );
      }
      plugin.trapped_in(&session(PAUSES.len()), &trap);
      let PluginState::Failed(why) = plugin.shown_state() else {
         panic!("still on");
      };
      assert_eq!(why, "trapped 4 times, last: boom");
   }

   #[test]
   fn a_foreign_plugin_remembers_that_it_is_wanted() {
      let (plugin, _) = plugin("foreign", First::Foreign);
      assert!(plugin.wanted() && plugin.turn_on().is_none() && plugin.start_over().is_none());
      assert!(!plugin.info().state.supported());
   }
}
