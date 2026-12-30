use std::{
   fmt::Display,
   path::Path,
};

use phoenix_hook::{
   Error,
   image::Image,
};
use phoenix_sigs::locate;
#[cfg(target_os = "macos")]
use phoenix_sigs::locate::macos::UnderFrame;

use crate::{
   config,
   detour::X86_STUB,
   health,
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
};

pub fn open(image: &Image<'static>, ix: &LazyMap<'_>, home: &Path) {
   health::critical("access_gate", let_in(image, ix));
   health::feature("notification_gate", || allow_alerts(image, ix));
   #[cfg(target_os = "macos")]
   if !X86_STUB {
      health::feature("webview_pages", || hold_pages_above(image, ix));
   }
   match config::read(home) {
      Ok(config) if config.patch_build_expiry => {
         health::feature("build_expiry", || never_expire(image, ix));
      },
      Ok(_) => {},
      Err(err) => {
         log::warn!("launcher.conf: {err}, builds expire as Discord set it");
      },
   }
}

fn let_in(image: &Image<'static>, ix: &LazyMap<'_>) -> Result<(), String> {
   const RETURN_TWO: &[u8] = &[0xB0, 2, 0xC3];

   let answer = if X86_STUB {
      RETURN_TWO
   } else {
      &locate::GATE_LEFT_OPEN
   };
   let gate = located::GATE_OF_ACCESS.get(ix).inspect_err(|err| {
      log::warn!("access gate: {err}, so it stays");
   })?;
   let opened = unsafe { image.write_code(gate, answer) };
   report("access gate", &opened, "access gate: kept from closing");
   opened.map_err(|err| err.to_string())
}

fn report(what: &str, written: &Result<(), Error>, done: impl Display) {
   match written {
      Ok(()) => log::info!("{done}"),
      Err(err) => log::error!("{what}: {err}"),
   }
}

fn allow_alerts(image: &Image<'static>, ix: &LazyMap<'_>) {
   let places = located::get("locate::access_enforced_patches", || {
      locate::access_enforced_patches(ix)
   });
   if let Some(places) = places.or_warn("access gate", "messages come without alerts") {
      let written = unsafe { locate::apply_patches(image, &places, true) };
      let done = "access gate: Discord doesn't use it, messages alert as usual";
      report("access gate", &written, done);
   }
}

fn never_expire(image: &Image<'static>, ix: &LazyMap<'_>) {
   if let Some(place) = located::BUILD_EXPIRY
      .get(ix)
      .or_warn("build expiry", "leaving it")
   {
      let not_expired = image.read(place.tail, place.len).map(<[u8]>::to_vec);
      let not_expired = not_expired.ok_or(Error::Unmapped { addr: place.tail });
      let written = not_expired.and_then(|code| unsafe { image.write_code(place.state, &code) });
      report("build expiry", &written, "this build never expires now");
   }
}

#[cfg(target_os = "macos")]
fn hold_pages_above(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("macos::shows_pages_below", || {
      locate::macos::shows_pages_below(ix)
   });
   let what = "webview pages_under_frame";
   if let Some(found) = found.or_warn(what, "leaving it") {
      let written = match &found {
         UnderFrame::Getter(getter) => unsafe { image.write_code(*getter, &locate::ANSWER_NO) },
         UnderFrame::Reads(places) => unsafe { locate::apply_patches(image, places, true) },
      };
      let done = format_args!("web pages: drawing under the window frame is off at {found:x?}");
      report(what, &written, done);
   }
}

#[cfg(windows)]
pub fn only_newer_builds(image: &Image<'static>, ix: &LazyMap<'_>) {
   let place = located::get("installed_build::only_newer", || {
      locate::installed_build::only_newer(ix)
   });
   match place {
      Ok(place) => {
         let written = unsafe { locate::apply_patches(image, &[place], true) };
         let done = "older builds: no longer offered as an update";
         report("older builds", &written, done);
      },
      Err(err) => log::info!("older builds: {err}, leaving the update check as shipped"),
   }
}
