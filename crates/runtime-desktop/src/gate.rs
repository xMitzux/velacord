use std::path::Path;

use phoenix_hook::{
   Error,
   image::Image,
};
use phoenix_sigs::locate;
#[cfg(target_os = "macos")]
use phoenix_sigs::locate::macos::UnderFrame;

use crate::{
   config,
   detour::X86_CODE,
   health,
   located::{
      self,
      LazyIndex,
   },
};

pub fn open(image: &Image<'static>, ix: &LazyIndex<'_>, home: &Path) {
   health::critical("access_gate", let_in(image, ix));
   health::feature("notification_gate", || allow_alerts(image, ix));
   #[cfg(target_os = "macos")]
   if !X86_CODE {
      health::feature("webview_pages", || keep_pages_over_frame(image, ix));
   }
   match config::read(home) {
      Ok(config) if config.patch_build_expiry => {
         health::feature("build_expiry", || never_expire(image, ix));
      },
      Ok(_) => {},
      Err(err) => {
         log::warn!("launcher.conf cannot be read: {err}, leaving build expiry as shipped");
      },
   }
}

fn let_in(image: &Image<'static>, ix: &LazyIndex<'_>) -> Result<(), String> {
   const RETURN_TWO: &[u8] = &[0xB0, 2, 0xC3];

   let answer = if X86_CODE {
      RETURN_TWO
   } else {
      &locate::NO_GATE
   };
   let gate = located::ACCESS_GATE.get(ix).inspect_err(|err| {
      log::warn!("access gate: {err}, leaving it");
   })?;
   let opened = unsafe { image.write_code(gate, answer) };
   match &opened {
      Ok(()) => log::info!("access gate: open"),
      Err(err) => log::error!("access gate: {err}"),
   }
   opened.map_err(|err| err.to_string())
}

fn allow_alerts(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let places = located::get("locate::access_enforced_patches", || {
      locate::access_enforced_patches(ix)
   });
   let places = match places {
      Ok(places) => places,
      Err(err) => {
         log::warn!("access gate: {err}, message alerts stay off");
         return;
      },
   };
   match unsafe { locate::apply_all(image, &places, true) } {
      Ok(()) => log::info!("access gate: not enforced, message alerts are on"),
      Err(err) => log::error!("access gate: {err}"),
   }
}

fn never_expire(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let place = match located::BUILD_EXPIRY.get(ix) {
      Ok(place) => place,
      Err(err) => {
         log::warn!("build expiry: {err}, leaving it");
         return;
      },
   };
   let not_expired = image.read(place.tail, place.len).map(<[u8]>::to_vec);
   let not_expired = not_expired.ok_or(Error::Unmapped { addr: place.tail });
   let written = not_expired.and_then(|code| unsafe { image.write_code(place.state, &code) });
   match written {
      Ok(()) => log::info!("build expiry: off"),
      Err(err) => log::error!("build expiry: {err}"),
   }
}

#[cfg(target_os = "macos")]
fn keep_pages_over_frame(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let found = located::get("macos::pages_under_frame", || {
      locate::macos::pages_under_frame(ix)
   });
   let found = match found {
      Ok(found) => found,
      Err(err) => {
         log::warn!("webview pages_under_frame: {err}, leaving it");
         return;
      },
   };
   let written = match &found {
      UnderFrame::Getter(getter) => unsafe { image.write_code(*getter, &locate::RETURN_FALSE) },
      UnderFrame::Reads(places) => unsafe { locate::apply_all(image, places, true) },
   };
   match written {
      Ok(()) => log::info!("webview: pages_under_frame disabled @ {found:x?}"),
      Err(err) => log::error!("webview pages_under_frame: {err}"),
   }
}

#[cfg(windows)]
pub fn only_newer_builds(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let place = located::get("installed_build::only_newer", || {
      locate::installed_build::only_newer(ix)
   });
   let place = match place {
      Ok(place) => place,
      Err(err) => {
         log::info!("older builds: {err}, leaving the update check as shipped");
         return;
      },
   };
   match unsafe { locate::apply_all(image, &[place], true) } {
      Ok(()) => log::info!("older builds: no longer offered as an update"),
      Err(err) => log::error!("older builds: {err}"),
   }
}
