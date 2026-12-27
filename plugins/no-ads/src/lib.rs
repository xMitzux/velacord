use std::{
   cell::RefCell,
   collections::BTreeMap,
};

use velacord::plugin::{
   log::{
      Level,
      write,
   },
   tweaks::{
      Held,
      hide,
   },
};

thread_local! {
   static GONE: RefCell<BTreeMap<&'static str, Held>> = const { RefCell::new(BTreeMap::new()) };
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "nitro",
      title = "Hide the Nitro row",
      description = "The Nitro row above your DMs",
      default = true
   )]
   nitro:  bool,
   #[setting(
      key = "shop",
      title = "Hide the Shop row",
      description = "The Shop row above your DMs",
      default = true
   )]
   shop:   bool,
   #[setting(
      key = "quests",
      title = "Hide the Quests row",
      description = "The Quests row above your DMs",
      default = true
   )]
   quests: bool,
   #[setting(
      key = "gift",
      title = "Hide the Gift button",
      description = "The Gift button next to the message box",
      default = true
   )]
   gift:   bool,
}

impl Options {
   const fn offers(&self) -> [(&'static str, bool); 4] {
      [
         ("dm.nitro", self.nitro),
         ("dm.shop", self.shop),
         ("dm.quests", self.quests),
         ("composer.gift", self.gift),
      ]
   }
}

fn apply(options: &Options) {
   for (offer, unwanted) in options.offers() {
      if !unwanted {
         GONE.with_borrow_mut(|gone| gone.remove(offer));
         continue;
      }
      if GONE.with_borrow(|gone| gone.contains_key(offer)) {
         continue;
      }
      match hide(offer) {
         Ok(held) => {
            GONE.with_borrow_mut(|gone| gone.insert(offer, held));
         },
         Err(err) => {
            write(
               Level::Warn,
               &format!("{offer} can't be hidden here and stays visible: {}", err.name()),
            );
         },
      }
   }
}

struct NoAds;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [],
   description: "Clears Nitro, Shop and Quests from above your DMs and the Gift button from the message box",
   version: "0.1.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoAds {
   async fn init() -> Result<(), String> {
      let options = Options::load();
      apply(&options);
      let wanted = options.offers().iter().any(|(_, unwanted)| *unwanted);
      if wanted && GONE.with_borrow(BTreeMap::is_empty) {
         return Err("Nothing could be hidden in this Discord version".to_owned());
      }
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
