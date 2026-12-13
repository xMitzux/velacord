use std::{
   collections::BTreeSet,
   sync::{
      Mutex,
      PoisonError,
   },
};

use phoenix_runtime::native::{
   self,
   Backdrop,
};

use crate::notices;

const SHADER_PLUGIN: &str = "shader-background";

static SHOWN: Mutex<BTreeSet<Reason>> = Mutex::new(BTreeSet::new());

pub fn drawn() -> bool {
   native::backdrop() == Backdrop::Drawn
}

pub fn changed() {
   crate::mana_theme::backdrop_changed();
   check();
}

pub fn check_soon() {
   if let Err(err) = std::thread::Builder::new()
      .name("velacord-backdrop-check".to_owned())
      .spawn(check)
   {
      log::warn!("backdrop: {err}");
   }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Reason {
   PluginOff,
   Declined,
   Failed(String),
   Stopped(String),
}

impl Reason {
   fn body(&self) -> String {
      let why = match self {
         Self::PluginOff => {
            "shader-background is off, and it draws this theme's background shader.".to_owned()
         },
         Self::Declined => {
            "shader-background's native code isn't allowed, and it draws this theme's background \
             shader."
               .to_owned()
         },
         Self::Failed(err) => format!("shader-background didn't start: {err}"),
         Self::Stopped(reason) => format!("The background shader stopped drawing. {reason}"),
      };
      format!("{why} Until it draws, the theme shows its surfaces opaque.")
   }
}

fn reason() -> Option<Reason> {
   if !crate::mana_theme::background_shader() || drawn() {
      return None;
   }
   let plugin = phoenix_runtime::plugins()
      .into_iter()
      .find(|plugin| plugin.name == SHADER_PLUGIN);
   let Some(plugin) = plugin.filter(|plugin| plugin.state.is_on()) else {
      return Some(Reason::PluginOff);
   };
   if native::declined(SHADER_PLUGIN) {
      return Some(Reason::Declined);
   }
   if let Some(err) = plugin.state.error() {
      return Some(Reason::Failed(err.to_owned()));
   }
   match native::backdrop() {
      Backdrop::Stopped(reason) => Some(Reason::Stopped(reason)),
      Backdrop::Drawn | Backdrop::Waiting => None,
   }
}

pub fn check() {
   let Some(reason) = reason() else {
      return;
   };
   if !SHOWN
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(reason.clone())
   {
      return;
   }
   log::info!("backdrop: {}", reason.body());
   let actions = match reason {
      Reason::Declined => {
         vec![notices::NoticeAction::new(
            "Allow Native Code",
            true,
            || {
               native::ask_again(SHADER_PLUGIN);
            },
         )]
      },
      _ => Vec::new(),
   };
   let shown = notices::show(notices::Notice {
      source: "Velacord".to_owned(),
      title: "Theme shader isn't drawing".to_owned(),
      body: Some(reason.body()),
      accent: None,
      duration: None,
      pressable: false,
      picture: None,
      actions,
   });
   if shown.is_none() {
      SHOWN
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .remove(&reason);
   }
}
