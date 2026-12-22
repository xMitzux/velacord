use std::cell::RefCell;

use velacord_sdk::{
   Tweak,
   stream_height,
   stream_kilobits,
   stream_rate,
};

use crate::{
   Options,
   Sharpen,
   velacord::plugin::{
      appearance::{
         Look,
         LookError,
         pick_picture,
         set_camera_picture,
      },
      log::{
         Level,
         write,
      },
      storage,
      tweaks::{
         Held,
         take,
      },
      ui::toast,
   },
};

const LEAST_HEIGHT: f64 = 144.0;
const MOST_HEIGHT: f64 = 2160.0;
const LEAST_RATE: f64 = 5.0;
const MOST_RATE: f64 = 144.0;
const LEAST_MEGABITS: f64 = 0.5;
const MOST_MEGABITS: f64 = 50.0;
const KILOBITS: f64 = 1000.0;
const PICTURE_PREFIX: &str = "background-";

thread_local! {
   static HELD: RefCell<Vec<Held>> = const { RefCell::new(Vec::new()) };
   static CAMERA: RefCell<Option<Look>> = const { RefCell::new(None) };
}

fn within(value: f64, least: f64, most: f64) -> Option<f64> {
   (value.is_finite() && value > 0.0).then(|| value.clamp(least, most))
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "every number is clamped to a small range first"
)]
fn wanted(options: &Options) -> Vec<String> {
   let sharpen = match options.sharpen {
      Sharpen::Off => None,
      Sharpen::AnyCard => Some(Tweak::SharperStreams),
      Sharpen::Nvidia => Some(Tweak::SharperStreamsNvidia),
   };
   let height = within(options.stream_height, LEAST_HEIGHT, MOST_HEIGHT);
   let rate = within(options.stream_rate, LEAST_RATE, MOST_RATE);
   let megabits = within(options.stream_megabits, LEAST_MEGABITS, MOST_MEGABITS);
   [
      sharpen.map(|tweak| tweak.name().to_owned()),
      height.map(|height| stream_height(height.round() as u16)),
      rate.map(|rate| stream_rate(rate.round() as u16)),
      megabits.map(|megabits| stream_kilobits((megabits * KILOBITS).round() as u32)),
   ]
   .into_iter()
   .flatten()
   .collect()
}

pub fn apply(options: &Options) {
   let held = wanted(options)
      .into_iter()
      .filter_map(|tweak| {
         take(&tweak)
            .inspect_err(|err| write(Level::Warn, &format!("{tweak}: {}", err.name())))
            .ok()
      })
      .collect();
   HELD.set(held);
}

fn pictures() -> Vec<String> {
   storage::list_files()
      .into_iter()
      .filter(|file| file.starts_with(PICTURE_PREFIX))
      .collect()
}

pub fn has_camera() -> bool {
   !pictures().is_empty()
}

fn show(file: &str) -> Result<(), String> {
   match set_camera_picture(file) {
      Ok(look) => {
         CAMERA.set(Some(look));
         Ok(())
      },
      Err(LookError::Failed(why)) => Err(why),
      Err(LookError::NotOnThisPlatform) => Err("not in this app".to_owned()),
   }
}

pub fn restore_camera() {
   if let Some(file) = pictures().first()
      && let Err(why) = show(file)
   {
      write(Level::Warn, &format!("camera background: {why}"));
   }
}

pub async fn choose_camera() {
   let file = match pick_picture().await {
      Ok(Some(file)) => file,
      Ok(None) => return,
      Err(LookError::Failed(why)) => {
         write(Level::Warn, &format!("camera background: {why}"));
         toast("This picture couldn't be used. Try a JPG, PNG or WebP file.");
         return;
      },
      Err(LookError::NotOnThisPlatform) => {
         toast("Your own camera background only works in the desktop app.");
         return;
      },
   };
   for old in pictures() {
      if old != file {
         storage::remove_file(&old);
      }
   }
   match show(&file) {
      Ok(()) => {
         toast("Saved. Now pick a video background without a play symbol in Discord.");
      },
      Err(why) => {
         write(Level::Warn, &format!("camera background: {why}"));
         toast("Your picture is saved, but this Discord version can't show it yet.");
      },
   }
}

pub fn forget_camera() {
   let saved = pictures();
   if saved.is_empty() {
      toast("There is no camera background to remove.");
      return;
   }
   for file in saved {
      storage::remove_file(&file);
   }
   CAMERA.set(None);
   toast("Removed. Pick a background in Discord again to see the change.");
}

#[cfg(test)]
mod tests {
   use super::within;

   #[test]
   fn zero_keeps_discords_choice_and_the_rest_stays_in_range() {
      assert_eq!(within(0.0, 144.0, 2160.0), None);
      assert_eq!(within(-5.0, 144.0, 2160.0), None);
      assert_eq!(within(f64::NAN, 144.0, 2160.0), None);
      assert_eq!(within(20.0, 144.0, 2160.0), Some(144.0));
      assert_eq!(within(900.0, 144.0, 2160.0), Some(900.0));
      assert_eq!(within(9000.0, 144.0, 2160.0), Some(2160.0));
   }
}
