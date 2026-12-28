use super::super::{
   actions::OnClick,
   chrome::Ui,
   raw::RawDiv,
};
use crate::{
   discord_pins,
   discord_version,
   settings,
   switches::Flag,
};

pub(super) const fn restart() -> Option<OnClick> {
   None
}

pub(super) fn rows(ui: &Ui) -> Vec<RawDiv> {
   static ASKED: Flag = Flag::off();
   let Some(pins) = discord_pins::last() else {
      if ASKED.turn(true) {
         std::thread::spawn(|| {
            if discord_pins::fetch().is_ok() {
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
      vec![ui.kit.text_block("Discord", &about)]
   }
}
