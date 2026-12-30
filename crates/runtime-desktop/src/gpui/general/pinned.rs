use super::super::{
   actions::CalledOnClick,
   chrome::Ui,
   raw::BareBox,
};
use crate::{
   discord_version,
   settings,
   switches::Flag,
   tested_builds,
};

pub(super) const fn restart() -> Option<CalledOnClick> {
   None
}

pub(super) fn rows(ui: &Ui) -> Vec<BareBox> {
   static ASKED: Flag = Flag::off();
   let Some(pins) = tested_builds::last() else {
      if ASKED.turn(true) {
         std::thread::spawn(|| {
            if tested_builds::fetch().is_ok() {
               settings::refresh();
            }
         });
      }
      return Vec::new();
   };
   let about = pins.summary(discord_version::installed().as_deref());
   if about.is_empty() {
      Vec::new()
   } else {
      vec![ui.kit.block_of_text("Discord", &about)]
   }
}
