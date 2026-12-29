use std::cell::RefCell;

use velacord_sdk::{
   app,
   tweaks::{
      self,
      Kept,
   },
};

const STRIP: &str = "image-metadata";
const ANNOUNCE: &str = "image-metadata.toasts";

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "enabled",
      title = "Enabled",
      about = "Strip metadata from images before they are uploaded.",
      usual = true
   )]
   enabled: bool,
   #[option(
      key = "notify",
      title = "Notify",
      about = "Show a short toast whenever an image was cleaned.",
      usual = false
   )]
   notify:  bool,
}

thread_local! {
   static STRIPPING: RefCell<Option<Kept>> = const { RefCell::new(None) };
   static ANNOUNCING: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

fn hold(slot: &'static std::thread::LocalKey<RefCell<Option<Kept>>>, id: &str, wanted: bool) {
   if !wanted {
      slot.set(None);
      return;
   }
   if slot.with_borrow(Option::is_some) {
      return;
   }
   match tweaks::hide(id) {
      Ok(held) => slot.set(Some(held)),
      Err(err) => app::warn(&format!("uploads can't be cleaned here: {}", err.name())),
   }
}

fn apply(options: &Options) {
   hold(&STRIPPING, STRIP, options.enabled);
   hold(&ANNOUNCING, ANNOUNCE, options.enabled && options.notify);
}

struct MetaStrip;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Removes hidden metadata (EXIF, GPS location, camera info, comments) from images before they are uploaded. Discord does not always remove this itself, so your location can travel with a photo. JPEG/PNG/WebP are cleaned losslessly (no quality change); BMP, TIFF and GIF are left as they are. On any error the original file is uploaded untouched, so uploads never break.",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for MetaStrip {
   async fn start() -> Result<(), String> {
      app::note("MetaStrip started");
      apply(&Options::load());
      Ok(())
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
