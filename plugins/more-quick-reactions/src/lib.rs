use velacord_sdk::{
   Trouble,
   app,
   tweaks::{
      self,
      Dial,
      Kept,
   },
};

const FEWEST: u8 = 1;
const MOST: u8 = 20;

velacord_sdk::options! {
   count = number(5.0),
      "Quick reactions",
      "How many emojis you can click right away when you point at a message, from 1 to 20";
}

velacord_sdk::memory! {
   ROW: Option<Kept>;
}

fn apply(options: &Options) -> Result<(), Trouble> {
   let count = (options.count.round() as u8).clamp(FEWEST, MOST);
   ROW.set(None);
   let held = tweaks::turn(Dial::QuickReactions(count))?;
   ROW.set(Some(held));
   Ok(())
}

struct MoreQuickReactions;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Puts up to 20 of your most used emojis into the bar that shows when you point at a message",
   version: "0.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MoreQuickReactions {
   async fn start() -> Result<(), String> {
      apply(&Options::load()).map_err(|err| {
         format!(
            "The row of quick reactions can't be changed in this Discord: {}",
            err.name()
         )
      })
   }

   async fn changed(_key: OptionsKey, options: Options) {
      if let Err(err) = apply(&options) {
         app::warn(&format!(
            "more-quick-reactions: the new number was not taken: {}",
            err.name()
         ));
      }
   }
}
