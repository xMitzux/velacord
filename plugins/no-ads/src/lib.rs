use std::{
   cell::RefCell,
   collections::BTreeMap,
};

use velacord_sdk::{
   app,
   tweaks::{
      self,
      Kept,
   },
};

thread_local! {
   static GONE: RefCell<BTreeMap<&'static str, Kept>> = const { RefCell::new(BTreeMap::new()) };
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "nitro",
      title = "Hide the Nitro row",
      about = "The Nitro row above your DMs",
      usual = true
   )]
   nitro:  bool,
   #[option(
      key = "shop",
      title = "Hide the Shop row",
      about = "The Shop row above your DMs",
      usual = true
   )]
   shop:   bool,
   #[option(
      key = "quests",
      title = "Hide the Quests row",
      about = "The Quests row above your DMs",
      usual = true
   )]
   quests: bool,
   #[option(
      key = "gift",
      title = "Hide the Gift button",
      about = "The Gift button next to the message box",
      usual = true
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
      match tweaks::hide(offer) {
         Ok(held) => {
            GONE.with_borrow_mut(|gone| gone.insert(offer, held));
         },
         Err(err) => {
            app::warn(&format!(
               "{offer} can't be hidden here and stays visible: {}",
               err.name()
            ));
         },
      }
   }
}

struct NoAds;

#[velacord_sdk::plugin(
   options: Options,
   description: "Clears Nitro, Shop and Quests from above your DMs and the Gift button from the message box",
   version: "0.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoAds {
   async fn start() -> Result<(), String> {
      let options = Options::load();
      apply(&options);
      let wanted = options.offers().iter().any(|(_, unwanted)| *unwanted);
      if wanted && GONE.with_borrow(BTreeMap::is_empty) {
         return Err("Nothing could be hidden in this Discord version".to_owned());
      }
      Ok(())
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
