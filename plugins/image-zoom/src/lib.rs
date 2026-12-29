use std::cell::Cell;

use velacord_sdk::{
   Tree,
   app,
   chat::{
      self,
      Lens,
   },
   store,
};

const SAVED: &str = "lens";
const SAVE_MS: u32 = 1_000;

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "saveZoomValues",
      title = "Remember zoom and lens size",
      about = "Keep the zoom and lens size you scrolled to for the next image",
      usual = true
   )]
   save_zoom_values: bool,
   #[option(
      key = "invertScroll",
      title = "Invert scroll",
      about = "Scroll up to zoom in and grow the lens",
      usual = true
   )]
   invert_scroll:    bool,
   #[option(
      key = "square",
      title = "Square lens",
      about = "Use a square lens instead of a round one",
      usual = false
   )]
   square:           bool,
   #[option(
      key = "zoom",
      title = "Zoom",
      about = "How much the lens magnifies, from 1 to 50",
      usual = 2.0
   )]
   zoom:             f64,
   #[option(
      key = "size",
      title = "Lens size",
      about = "Size of the lens in pixels, from 50 to 1000",
      usual = 250.0
   )]
   size:             f64,
   #[option(
      key = "zoomSpeed",
      title = "Zoom speed",
      about = "How fast scrolling changes the zoom and lens size, from 0.1 to 5",
      usual = 0.5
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

#[expect(
   clippy::cast_possible_truncation,
   reason = "clamped to small ranges first"
)]
fn narrow(value: f64, low: f64, high: f64) -> f32 {
   value.clamp(low, high) as f32
}

fn saved() -> Option<(f32, f32)> {
   let stored = Tree::parse(&store::read(SAVED)?)?;
   let zoom = stored.number("zoom")?;
   let size = stored.number("size")?;
   Some((narrow(zoom, 1.0, 50.0), narrow(size, 50.0, 1000.0)))
}

fn apply(options: &Options) {
   let (zoom, size) = options.save_zoom_values.then(saved).flatten().unwrap_or((
      narrow(options.zoom, 1.0, 50.0),
      narrow(options.size, 50.0, 1000.0),
   ));
   LAST.set(Some((zoom, size)));
   let lens = Lens {
      zoom,
      size,
      speed: narrow(options.zoom_speed, 0.1, 5.0),
      square: options.square,
      upside_down: options.invert_scroll,
   };
   if !chat::set_lens(Some(lens)) {
      app::note("image-zoom: the media viewer cannot be zoomed on this build of Discord");
   }
}

fn remember(lens: &Lens) {
   let now = (lens.zoom, lens.size);
   if LAST.get() == Some(now) {
      return;
   }
   LAST.set(Some(now));
   if !Options::load().save_zoom_values {
      return;
   }
   let json = format!("{{\"zoom\":{},\"size\":{}}}", lens.zoom, lens.size);
   if let Err(err) = store::write(SAVED, &json) {
      app::warn(&format!("image-zoom: saving the lens: {err:?}"));
   }
}

struct ImageZoom;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   platform: ["windows-x86_64"],
   description: "Shows a magnifying lens while you hold the left mouse button on an opened image. Scroll to zoom, hold Shift and scroll to change the lens size. A short click still zooms like Discord does",
   version: "1.1.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ImageZoom {
   async fn start() -> Result<(), String> {
      apply(&Options::load());
      app::later(Hook::Save, 0);
      Ok(())
   }

   async fn later(_tag: Hook, _id: u64) {
      if SAVING.replace(true) {
         return;
      }
      loop {
         app::sleep(SAVE_MS).await;
         if let Some(lens) = chat::lens_now() {
            remember(&lens);
         }
      }
   }

   async fn changed(key: OptionsKey, options: Options) {
      if matches!(key, OptionsKey::Zoom | OptionsKey::Size) || !options.save_zoom_values {
         store::forget(SAVED);
      }
      apply(&options);
   }
}
