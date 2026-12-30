use velacord_sdk::{
   app,
   clock,
   marks,
   marks::{
      Drawing,
      Marker,
      Place,
   },
};

const ONE_DAY: u64 = 86_400_000;
const TICK_MS: u32 = 60_000;
const ORANGE: u32 = 0xFFF0_8A3C;
const RED: u32 = 0xFFF2_3F43;
const TAG: u32 = 1;
const CLOCK: u32 = 2;

impl Young {
   const fn days(self) -> u64 {
      match self {
         Self::Week => 7,
         Self::Month => 30,
         Self::Quarter => 90,
      }
   }
}

velacord_sdk::options! {
   young = one_of Young {
      *Week as "7" "7 days",
      Month as "30" "30 days",
      Quarter as "90" "90 days",
   },
      "Tag accounts younger than",
      "People whose Discord account is younger than this get a tag next to their name";
}

velacord_sdk::memory! {
   NOW: Cell<u64>;
   ME: Cell<u64>;
   LIMIT_DAYS: Cell<u64> = 7;
   DECORATOR: Option<Marker>;
}

fn label(age_days: u64) -> String {
   match age_days {
      0 => "New account · today".to_owned(),
      1 => "New account · 1 day".to_owned(),
      days => format!("New account · {days} days"),
   }
}

fn tag_for(user: u64, at: u64, limit_days: u64) -> Option<(String, u32)> {
   let created = clock::made(user);
   if user == 0 || created > at.saturating_add(ONE_DAY) {
      return None;
   }
   let age_days = at.saturating_sub(created) / ONE_DAY;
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
      Some(Drawing::words(text, color))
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
      let young = clock::first_id(at - 3 * ONE_DAY);
      let old = clock::first_id(at - 400 * ONE_DAY);
      assert_eq!(
         tag_for(young, at, 7).map(|(text, _)| text),
         Some("New account · 3 days".to_owned())
      );
      assert!(tag_for(old, at, 7).is_none());
      assert!(tag_for(0, at, 7).is_none());
   }
}
