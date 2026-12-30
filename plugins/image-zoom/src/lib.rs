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

velacord_sdk::options! {
   save_zoom_values = switch(on),
      "Remember zoom and lens size",
      "Keep the zoom and lens size you scrolled to for the next image";

   invert_scroll = switch(on),
      "Invert scroll",
      "Scrolling up zooms in and makes the lens bigger";

   square = switch(off),
      "Square lens",
      "Use a square lens instead of a round one";

   zoom = number(2.0),
      "Zoom",
      "How much the lens magnifies, from 1 to 50";

   size = number(250.0),
      "Lens size",
      "Size of the lens in pixels, from 50 to 1000";

   zoom_speed = number(0.5),
      "Zoom speed",
      "How fast scrolling changes the zoom and lens size, from 0.1 to 5";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Save,
}

velacord_sdk::memory! {
   SAVING: Cell<bool>;
   LAST: Cell<Option<(f32, f32)>>;
}

#[expect(clippy::cast_possible_truncation, reason = "it stays in a small range")]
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
