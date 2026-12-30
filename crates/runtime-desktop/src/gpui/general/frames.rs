use super::super::{
   actions::click,
   chrome::{
      Choice,
      Ui,
   },
   raw::{
      BareBox,
      share_done,
   },
};
use crate::{
   config::{
      self,
      StarterConfig,
   },
   frame_limit,
   settings,
};

struct Limit {
   id:      &'static str,
   title:   &'static str,
   about:   &'static str,
   options: &'static [(&'static str, u16)],
   field:   fn(&mut StarterConfig) -> &mut u16,
}

const IN_FRONT: Limit = Limit {
   id:      "velacord-frames-front",
   title:   "Frame rate while you use Discord",
   about:   "How often Discord draws at most, roughly. Lower saves processor and graphics card \
             time, higher looks smoother when you scroll.",
   options: &[("No limit", 0), ("60 FPS", 60), ("30 FPS", 30)],
   field:   |config| &mut config.front_frames,
};

const BEHIND: Limit = Limit {
   id:      "velacord-frames-behind",
   title:   "Frame rate while you use another app",
   about:   "The same while a game or another app is in front. Streams and videos you watch on \
             the side run at this rate too.",
   options: &[
      ("Same as above", 0),
      ("60 FPS", 60),
      ("30 FPS", 30),
      ("15 FPS", 15),
   ],
   field:   |config| &mut config.behind_frames,
};

impl Limit {
   fn set(&self, frames: u16) {
      let store = |frames| config::update(|config| *(self.field)(config) = frames);
      store(frames);
      if !frame_limit::follow_settings() {
         store(0);
         phoenix_ui_desktop::toast("Velacord can't change how often Discord draws on this PC.");
      }
      std::thread::spawn(config::store_or_warn);
      settings::refresh();
   }

   fn row(&'static self, ui: &Ui, mut config: StarterConfig) -> BareBox {
      let now = *(self.field)(&mut config);
      let options = self.options.iter();
      let choice = Choice {
         id:      self.id,
         options: options
            .clone()
            .map(|&(name, frames)| (name, click(move || self.set(frames))))
            .collect(),
         chosen:  options.clone().position(|(_, frames)| *frames == now),
         none:    self.options[0].0,
      };
      let about = ui
         .kit
         .div()
         .with(ui.kit.block_of_text(self.title, self.about));
      let row = ui
         .spread_row(16.0)
         .styled(|s| s.inset_both(0.0, 10.0))
         .with(about.styled(|s| s.wide(share_done(0.66))));
      if let Some(select) = ui.native_choice(&choice, share_done(0.3)) {
         return row.with(select);
      }
      let (picker, menu) = ui.own_choice(&choice);
      ui.stack(8.0).with(row).with(picker).with_all(menu)
   }
}

pub(super) fn performance(ui: &Ui) -> Vec<BareBox> {
   let config = config::load();
   let memory = ui.switch(
      "velacord-low-memory",
      "Keep memory use low",
      Some(
         "Hands memory Discord isn't using back to Windows, also while Discord is open or you are \
          in a call. Nothing is lost, Windows brings it back when Discord needs it.",
      ),
      config.low_memory,
      super::setting(|config, on| config.low_memory = on),
   );
   vec![memory, IN_FRONT.row(ui, config), BEHIND.row(ui, config)]
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn each_limit_has_its_own_setting() {
      let mut config = StarterConfig::default();
      *(IN_FRONT.field)(&mut config) = 60;
      *(BEHIND.field)(&mut config) = 15;
      assert_eq!((config.front_frames, config.behind_frames), (60, 15));
   }

   #[test]
   fn no_limit_comes_first() {
      for limit in [IN_FRONT, BEHIND] {
         assert_eq!(limit.options[0].1, 0, "{}", limit.title);
      }
   }
}
