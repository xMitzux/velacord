use std::cell::RefCell;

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

const STRIP: &str = "image-metadata";
const ANNOUNCE: &str = "image-metadata.toasts";

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "enabled",
      title = "Enabled",
      description = "Strip metadata from images before they are uploaded.",
      default = true
   )]
   enabled: bool,
   #[setting(
      key = "notify",
      title = "Notify",
      description = "Show a short toast whenever an image was cleaned.",
      default = false
   )]
   notify:  bool,
}

thread_local! {
   static STRIPPING: RefCell<Option<Held>> = const { RefCell::new(None) };
   static ANNOUNCING: RefCell<Option<Held>> = const { RefCell::new(None) };
}

fn hold(slot: &'static std::thread::LocalKey<RefCell<Option<Held>>>, id: &str, wanted: bool) {
   if !wanted {
      slot.set(None);
      return;
   }
   if slot.with_borrow(Option::is_some) {
      return;
   }
   match hide(id) {
      Ok(held) => slot.set(Some(held)),
      Err(err) => write(Level::Warn, &format!("uploads can't be cleaned here: {}", err.name())),
   }
}

fn apply(options: &Options) {
   hold(&STRIPPING, STRIP, options.enabled);
   hold(&ANNOUNCING, ANNOUNCE, options.enabled && options.notify);
}

struct MetaStrip;

#[velacord_sdk::plugin(
   platform: "desktop",
   settings: Options,
   description: "Removes hidden metadata (EXIF, GPS location, camera info, comments) from images before they are uploaded. Discord only strips this inconsistently — JPEGs mostly, but PNG text chunks and file-attachment uploads keep it, so your location can travel with a photo. JPEG/PNG/WebP are cleaned losslessly (no quality change); BMP, TIFF and GIF are left as they are. On any error the original file is uploaded untouched, so uploads never break.",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for MetaStrip {
   async fn init() -> Result<(), String> {
      write(Level::Info, "MetaStrip started");
      apply(&Options::load());
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
