#![cfg(windows)]

mod canvas;
mod field;
mod scene;
mod window;

use std::{
   sync::{
      Arc,
      Mutex,
      atomic::AtomicIsize,
      mpsc,
   },
   time::{
      Duration,
      Instant,
   },
};

use field::Field;
use phoenix_runtime::{
   Denied,
   LockFace,
   LockMood,
};
use window::Order;

use crate::{
   modal::redraw_overlays,
   switches::{
      Flag,
      locked,
   },
   threads,
};

const STARTING_MAY_TAKE: Duration = Duration::from_secs(5);

static STATE: Mutex<Option<State>> = Mutex::new(None);
static KEEPER: AtomicIsize = AtomicIsize::new(0);
static IS_ON: Flag = Flag::off();

struct State {
   id:     u64,
   face:   Arc<LockFace>,
   field:  Field,
   text:   String,
   mood:   LockMood,
   shaken: Option<Instant>,
}

impl State {
   const fn takes_keys(&self) -> bool {
      matches!(self.mood, LockMood::Quiet | LockMood::Wrong)
   }
}

pub fn is_on() -> bool {
   IS_ON.is_on()
}

fn with_state<T>(change: impl FnOnce(&mut State) -> T) -> Option<T> {
   locked(&STATE).as_mut().map(change)
}

pub fn show(id: u64, face: &LockFace) -> Result<(), Denied> {
   {
      let mut state = locked(&STATE);
      match &mut *state {
         Some(state) if state.id == id => {
            if *state.face != *face {
               state.face = Arc::new(face.clone());
            }
         },
         Some(_) => return Err(Denied::Failed),
         nobody => {
            *nobody = Some(State {
               id,
               face: Arc::new(face.clone()),
               field: Field::default(),
               text: String::new(),
               mood: LockMood::Quiet,
               shaken: None,
            });
         },
      }
   }
   if !IS_ON.turn(true) {
      window::tell(Order::Redraw);
      return Ok(());
   }
   redraw_overlays();
   let (ready, is_ready) = mpsc::channel();
   let started = threads::spawn("velacord-lock", move || window::run(&ready));
   if let Err(err) = &started {
      log::warn!("lock screen: its thread didn't start: {err}");
   }
   if started.is_ok() && is_ready.recv_timeout(STARTING_MAY_TAKE) == Ok(true) {
      log::info!("lock screen: on");
      return Ok(());
   }
   open(id);
   Err(Denied::Failed)
}

pub fn answer(id: u64, text: &str, mood: LockMood) {
   let changed = with_state(|state| {
      if state.id != id {
         return false;
      }
      text.clone_into(&mut state.text);
      if matches!(mood, LockMood::Wrong | LockMood::Wait | LockMood::Lost) {
         state.field.clear();
      }
      if mood == LockMood::Wrong || (mood == LockMood::Wait && state.mood != LockMood::Wait) {
         state.shaken = Some(Instant::now());
      }
      state.mood = mood;
      true
   });
   if changed == Some(true) {
      window::tell(Order::Redraw);
   }
}

pub fn open(id: u64) {
   {
      let mut state = locked(&STATE);
      if state.as_ref().is_none_or(|state| state.id != id) {
         return;
      }
      *state = None;
   }
   IS_ON.turn(false);
   window::tell(Order::Leave);
   redraw_overlays();
   log::info!("lock screen: off");
}

fn submit() {
   let entered = with_state(|state| {
      if !state.takes_keys() {
         return None;
      }
      let text = state.field.take()?;
      state.mood = LockMood::Busy;
      state.text.clear();
      Some((state.id, text))
   });
   if let Some((id, text)) = entered.flatten() {
      phoenix_runtime::lock_entered(id, text);
   }
}

fn restart() {
   if let Err(err) = crate::recovery::restart() {
      log::error!("lock screen: the restart failed: {err}");
   }
}
