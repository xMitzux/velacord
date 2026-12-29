use std::sync::Mutex;

use crate::{
   ZoomLens,
   wasm::{
      bindings::velacord::api::chat::Lens,
      lock,
   },
};

struct User(Mutex<Option<String>>);

static ZOOM: User = User(Mutex::new(None));
static LOUDER: User = User(Mutex::new(None));

impl User {
   fn is_now(&self, plugin: Option<&str>) {
      *lock(&self.0) = plugin.map(str::to_owned);
   }

   fn leaves(&self, plugin: &str) -> bool {
      lock(&self.0).take_if(|user| user == plugin).is_some()
   }
}

pub(super) fn zoom(plugin: &str, lens: Option<&Lens>) -> bool {
   ZOOM.is_now(lens.map(|_| plugin));
   let lens = lens.map(|lens| {
      ZoomLens {
         zoom:   lens.zoom,
         size:   lens.size,
         speed:  lens.speed,
         square: lens.square,
         invert: lens.upside_down,
      }
   });
   crate::platform().is_some_and(|platform| platform.set_image_zoom(lens))
}

pub(super) fn current_zoom() -> Option<Lens> {
   let lens = crate::platform()?.image_zoom_lens()?;
   Some(Lens {
      zoom:        lens.zoom,
      size:        lens.size,
      speed:       lens.speed,
      square:      lens.square,
      upside_down: lens.invert,
   })
}

pub(super) fn louder(plugin: &str, factor: f32) -> bool {
   LOUDER.is_now((factor > 1.0).then_some(plugin));
   crate::platform().is_some_and(|platform| platform.set_volume_boost(factor))
}

pub(crate) fn plugin_stopped(plugin: &str) {
   let (zoomed, louder) = (ZOOM.leaves(plugin), LOUDER.leaves(plugin));
   let Some(platform) = crate::platform() else {
      return;
   };
   if zoomed {
      platform.set_image_zoom(None);
   }
   if louder {
      platform.set_volume_boost(1.0);
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_the_last_user_gives_it_back() {
      let user = User(Mutex::new(None));
      user.is_now(Some("one"));
      user.is_now(Some("two"));
      assert!(!user.leaves("one"));
      assert!(user.leaves("two") && !user.leaves("two"));
   }
}
