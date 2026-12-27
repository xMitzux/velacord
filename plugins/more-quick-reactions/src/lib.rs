use std::cell::RefCell;

use velacord::plugin::{
   log::{
      Level,
      write,
   },
   tweaks::{
      Held,
      take,
   },
   ui::UiError,
};
use velacord_sdk::quick_reactions;

const FEWEST: u8 = 1;
const MOST: u8 = 20;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "count",
      title = "Quick reactions",
      description = "How many emojis you can click right away when you point at a message, from 1 to 20",
      default = 5.0
   )]
   count: f64,
}

thread_local! {
   static ROW: RefCell<Option<Held>> = const { RefCell::new(None) };
}

fn apply(options: &Options) -> Result<(), UiError> {
   let count = (options.count.round() as u8).clamp(FEWEST, MOST);
   ROW.set(None);
   let held = take(&quick_reactions(count))?;
   ROW.set(Some(held));
   Ok(())
}

struct MoreQuickReactions;

#[velacord_sdk::plugin(
   platform: "desktop",
   settings: Options,
   grants: [],
   description: "Puts up to 20 of your most used emojis into the bar that shows when you point at a message",
   version: "0.1.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MoreQuickReactions {
   async fn init() -> Result<(), String> {
      apply(&Options::load())
         .map_err(|err| format!("The row of quick reactions can't be changed in this Discord: {}", err.name()))
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      if let Err(err) = apply(&options) {
         write(Level::Warn, &format!("more-quick-reactions: the new number was not taken: {}", err.name()));
      }
   }
}
