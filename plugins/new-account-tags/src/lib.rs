use std::cell::{
   Cell,
   RefCell,
};

use velacord_sdk::{
   app,
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
};

const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const DAY_MS: u64 = 86_400_000;
const TICK_MS: u32 = 60_000;
const ORANGE: u32 = 0xFFF0_8A3C;
const RED: u32 = 0xFFF2_3F43;
const TAG: u32 = 1;
const CLOCK: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Young {
   #[offer(value = "7", label = "7 days")]
   Week,
   #[offer(value = "30", label = "30 days")]
   Month,
   #[offer(value = "90", label = "90 days")]
   Quarter,
}

impl Young {
   const fn days(self) -> u64 {
      match self {
         Self::Week => 7,
         Self::Month => 30,
         Self::Quarter => 90,
      }
   }
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "young",
      title = "Tag accounts younger than",
      about = "People whose Discord account is younger than this get a tag next to their name",
      usual = Young::Week
   )]
   young: Young,
}

thread_local! {
   static NOW: Cell<u64> = const { Cell::new(0) };
   static ME: Cell<u64> = const { Cell::new(0) };
   static LIMIT_DAYS: Cell<u64> = const { Cell::new(7) };
   static DECORATOR: RefCell<Option<Marker>> = const { RefCell::new(None) };
}

fn label(age_days: u64) -> String {
   match age_days {
      0 => "New account · today".to_owned(),
      1 => "New account · 1 day".to_owned(),
      days => format!("New account · {days} days"),
   }
}

fn tag_for(user: u64, at: u64, limit_days: u64) -> Option<(String, u32)> {
   let created = (user >> 22) + DISCORD_EPOCH;
   if user == 0 || created > at.saturating_add(DAY_MS) {
      return None;
   }
   let age_days = at.saturating_sub(created) / DAY_MS;
   (age_days < limit_days).then(|| (label(age_days), if age_days < 2 { RED } else { ORANGE }))
}

struct NewAccountTags;

#[velacord_sdk::plugin(
   options: Options,
   description: "Puts a tag next to people in chat whose Discord account is only a few days old, a common sign of spam and alt accounts",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NewAccountTags {
   async fn start() -> Result<(), String> {
      NOW.set(app::clock());
      ME.set(app::me().unwrap_or(0));
      LIMIT_DAYS.set(Options::load().young.days());
      let decorator = marks::add(TAG, Place::AuthorName, 0)?;
      DECORATOR.set(Some(decorator));
      app::later(CLOCK, 0);
      Ok(())
   }

   fn draw(tag: u32, id: u64) -> Option<Drawing> {
      if tag != TAG || id == ME.get() {
         return None;
      }
      let (text, color) = tag_for(id, NOW.get(), LIMIT_DAYS.get())?;
      Some(Drawing {
         pieces: vec![Piece {
            text,
            color: Some(color),
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }

   async fn later(tag: u32, _id: u64) {
      if tag != CLOCK {
         return;
      }
      loop {
         app::sleep(TICK_MS).await;
         NOW.set(app::clock());
         ME.set(app::me().unwrap_or(0));
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      LIMIT_DAYS.set(options.young.days());
      DECORATOR.with_borrow(|decorator| {
         if let Some(decorator) = decorator {
            decorator.refresh(None);
         } else {
            app::note("new-account-tags: no name decoration in this build");
         }
      });
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn tags_only_young_accounts() {
      let at = 1_765_000_000_000;
      let young = (at - 3 * DAY_MS - DISCORD_EPOCH) << 22;
      let old = (at - 400 * DAY_MS - DISCORD_EPOCH) << 22;
      assert_eq!(
         tag_for(young, at, 7).map(|(text, _)| text),
         Some("New account · 3 days".to_owned())
      );
      assert!(tag_for(old, at, 7).is_none());
      assert!(tag_for(0, at, 7).is_none());
   }
}
