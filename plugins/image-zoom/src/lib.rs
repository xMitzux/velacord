use std::cell::Cell;

use velacord::plugin::{
   host::{
      defer,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   storage,
   ui::{
      ZoomLens,
      image_zoom_lens,
      set_image_zoom,
   },
};

const SAVED: &str = "lens";
const SAVE_MS: u32 = 1_000;

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "saveZoomValues",
      title = "Remember zoom and lens size",
      description = "Keep the zoom and lens size you scrolled to for the next image",
      default = true
   )]
   save_zoom_values: bool,
   #[setting(
      key = "invertScroll",
      title = "Invert scroll",
      description = "Scroll up to zoom in and grow the lens",
      default = true
   )]
   invert_scroll:    bool,
   #[setting(key = "square", title = "Square lens", description = "Use a square lens instead of a round one", default = false)]
   square:           bool,
   #[setting(key = "zoom", title = "Zoom", description = "How much the lens magnifies, from 1 to 50", default = 2.0)]
   zoom:             f64,
   #[setting(key = "size", title = "Lens size", description = "Size of the lens in pixels, from 50 to 1000", default = 250.0)]
   size:             f64,
   #[setting(
      key = "zoomSpeed",
      title = "Zoom speed",
      description = "How fast scrolling changes the zoom and lens size, from 0.1 to 5",
      default = 0.5
   )]
   zoom_speed:       f64,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Save,
}

thread_local! {
   static SAVING: Cell<bool> = const { Cell::new(false) };
   static LAST: Cell<Option<(f32, f32)>> = const { Cell::new(None) };
}

#[expect(clippy::cast_possible_truncation, reason = "clamped to small ranges first")]
fn narrow(value: f64, low: f64, high: f64) -> f32 {
   value.clamp(low, high) as f32
}

fn saved() -> Option<(f32, f32)> {
   let stored = Value::parse(&storage::get(SAVED)?)?;
   let zoom = stored.get("zoom")?.number()?;
   let size = stored.get("size")?.number()?;
   Some((narrow(zoom, 1.0, 50.0), narrow(size, 50.0, 1000.0)))
}

fn apply(options: &Options) {
   let (zoom, size) = options
      .save_zoom_values
      .then(saved)
      .flatten()
      .unwrap_or((narrow(options.zoom, 1.0, 50.0), narrow(options.size, 50.0, 1000.0)));
   LAST.set(Some((zoom, size)));
   let lens = ZoomLens {
      zoom,
      size,
      speed: narrow(options.zoom_speed, 0.1, 5.0),
      square: options.square,
      invert: options.invert_scroll,
   };
   if !set_image_zoom(Some(lens)) {
      write(Level::Info, "image-zoom: the media viewer cannot be zoomed on this build of Discord");
   }
}

fn remember(lens: &ZoomLens) {
   let now = (lens.zoom, lens.size);
   if LAST.get() == Some(now) {
      return;
   }
   LAST.set(Some(now));
   if !Options::load().save_zoom_values {
      return;
   }
   let json = format!("{{\"zoom\":{},\"size\":{}}}", lens.zoom, lens.size);
   if let Err(err) = storage::set(SAVED, &json) {
      write(Level::Warn, &format!("image-zoom: saving the lens: {err:?}"));
   }
}

struct ImageZoom;

#[velacord_sdk::plugin(
   settings: Options,
   tags: Hook,
   platform: ["windows-x86_64"],
   description: "Shows a magnifying lens while you hold the left mouse button on an opened image. Scroll to zoom, hold Shift and scroll to change the lens size. A short click still zooms like Discord does",
   version: "1.1.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ImageZoom {
   async fn init() -> Result<(), String> {
      apply(&Options::load());
      defer(Hook::Save.into(), 0);
      Ok(())
   }

   async fn deferred(_tag: Hook, _id: u64) {
      if SAVING.replace(true) {
         return;
      }
      loop {
         sleep(SAVE_MS).await;
         if let Some(lens) = image_zoom_lens() {
            remember(&lens);
         }
      }
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      if matches!(key, OptionsKey::Zoom | OptionsKey::Size) || !options.save_zoom_values {
         storage::delete(SAVED);
      }
      apply(&options);
   }
}
