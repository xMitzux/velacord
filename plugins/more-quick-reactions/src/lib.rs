use std::cell::RefCell;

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

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "count",
      title = "Quick reactions",
      about = "How many emojis you can click right away when you point at a message, from 1 to 20",
      usual = 5.0
   )]
   count: f64,
}

thread_local! {
   static ROW: RefCell<Option<Kept>> = const { RefCell::new(None) };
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
