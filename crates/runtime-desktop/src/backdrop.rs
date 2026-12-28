use std::{
   collections::BTreeSet,
   sync::{
      Mutex,
      MutexGuard,
      PoisonError,
   },
   thread,
};

use phoenix_runtime::native::{
   self,
   Backdrop,
};

use crate::{
   mana_theme,
   notices::{
      self,
      Notice,
      NoticeAction,
   },
};

const DRAWS_IT: &str = "shader-background";

static TOLD: Mutex<BTreeSet<Cause>> = Mutex::new(BTreeSet::new());

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Cause {
   Off,
   NotAllowed,
   NotStarted(String),
   Stopped(String),
}

impl Cause {
   fn now() -> Option<Self> {
      if drawn() || !mana_theme::background_shader() {
         return None;
      }
      let plugin = phoenix_runtime::plugins()
         .into_iter()
         .find(|plugin| plugin.name == DRAWS_IT);
      let state = plugin
         .map(|plugin| plugin.state)
         .filter(|state| state.is_on());
      let Some(state) = state else {
         return Some(Self::Off);
      };
      if native::declined(DRAWS_IT) {
         return Some(Self::NotAllowed);
      }
      match (state.error(), native::backdrop()) {
         (Some(err), _) => Some(Self::NotStarted(err.to_owned())),
         (None, Backdrop::Stopped(why)) => Some(Self::Stopped(why)),
         (None, Backdrop::Drawn | Backdrop::Waiting) => None,
      }
   }

   fn text(&self) -> String {
      let cause = match self {
         Self::Off => format!("{DRAWS_IT} is off, and it draws this theme's background shader."),
         Self::NotAllowed => {
            format!(
               "{DRAWS_IT}'s native code isn't allowed, and it draws this theme's background \
                shader."
            )
         },
         Self::NotStarted(err) => format!("{DRAWS_IT} didn't start: {err}"),
         Self::Stopped(why) => format!("The background shader stopped drawing. {why}"),
      };
      cause + " Until it draws, the theme shows its surfaces opaque."
   }

   fn way_out(&self) -> Option<NoticeAction> {
      (*self == Self::NotAllowed).then(|| {
         NoticeAction::new("Allow Native Code", true, || {
            native::ask_again(DRAWS_IT);
         })
      })
   }
}

fn told() -> MutexGuard<'static, BTreeSet<Cause>> {
   TOLD.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn drawn() -> bool {
   native::backdrop() == Backdrop::Drawn
}

pub fn changed() {
   mana_theme::backdrop_changed();
   tell();
}

pub fn check_soon() {
   let thread = thread::Builder::new().name("velacord-backdrop-check".to_owned());
   if let Err(err) = thread.spawn(tell) {
      log::warn!("backdrop: {err}");
   }
}

fn tell() {
   let Some(cause) = Cause::now().filter(|cause| told().insert(cause.clone())) else {
      return;
   };
   let text = cause.text();
   log::info!("backdrop: {text}");
   let shown = notices::show(Notice {
      source:   "Velacord".to_owned(),
      title:    "Theme shader isn't drawing".to_owned(),
      body:     Some(text),
      accent:   None,
      duration: None,
      picture:  None,
      actions:  cause.way_out().into_iter().collect(),
   });
   if shown.is_none() {
      told().remove(&cause);
   }
}
