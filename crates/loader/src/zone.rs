use std::env;

const VARIABLE: &str = "TZ";

pub fn settle() {
   if env::var_os(VARIABLE).is_some() {
      return;
   }
   match missing() {
      Ok(None) => {},
      Ok(Some(zone)) => {
         unsafe { env::set_var(VARIABLE, &zone) };
         log::info!("timezone: {zone}");
      },
      Err(problem) => log::warn!("timezone: {problem}"),
   }
}

#[cfg(windows)]
fn missing() -> Result<Option<String>, String> {
   #[repr(C)]
   struct Zone {
      rules:  [u32; 43],
      name:   [u16; 128],
      no_dst: u32,
   }

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn GetDynamicTimeZoneInformation(zone: *mut Zone) -> u32;
   }

   let mut zone = std::mem::MaybeUninit::<Zone>::zeroed();
   if unsafe { GetDynamicTimeZoneInformation(zone.as_mut_ptr()) } == u32::MAX {
      return Err(std::io::Error::last_os_error().to_string());
   }
   let name = unsafe { zone.assume_init() }.name.into_iter();
   let name = name.take_while(|unit| *unit != 0).collect::<Vec<_>>();
   Ok(discord_lacks(&String::from_utf16_lossy(&name)).map(str::to_owned))
}

#[cfg(windows)]
fn discord_lacks(windows_name: &str) -> Option<&'static str> {
   const LACKING: [(&str, &str); 5] = [
      ("Alberta Standard Time", "America/Edmonton"),
      ("British Columbia Standard Time", "America/Vancouver"),
      ("Manitoba Standard Time", "America/Winnipeg"),
      ("Mid-Atlantic Standard Time", "Etc/GMT+2"),
      ("Kamchatka Standard Time", "Asia/Kamchatka"),
   ];
   let known = LACKING.iter().find(|(name, _)| *name == windows_name);
   known.map(|(_, zone)| *zone)
}

#[cfg(target_os = "linux")]
fn missing() -> Result<Option<String>, String> {
   use std::{
      fs,
      path::PathBuf,
   };

   const CHOSEN: &str = "/etc/localtime";

   let zone = |file: &PathBuf| within_zones(&file.to_string_lossy()).map(str::to_owned);
   if fs::read_link(CHOSEN).is_ok_and(|link| zone(&link).is_some()) {
      return Ok(None);
   }
   let file = fs::canonicalize(CHOSEN).map_err(|err| format!("{CHOSEN}: {err}"))?;
   let found = zone(&file).filter(|zone| !zone.is_empty());
   let nowhere = || {
      format!(
         "{CHOSEN} points at {}, that isn't the name of a zone",
         file.display()
      )
   };
   found.map(Some).ok_or_else(nowhere)
}

#[cfg(any(target_os = "linux", test))]
fn within_zones(path: &str) -> Option<&str> {
   path.rsplit_once("zoneinfo/").map(|(_, zone)| zone)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_zone_is_the_path_below_zoneinfo() {
      for (path, zone) in [
         (
            "/var/db/zoneinfo/Asia/Ho_Chi_Minh",
            Some("Asia/Ho_Chi_Minh"),
         ),
         ("zoneinfo/Etc/GMT+2", Some("Etc/GMT+2")),
         ("/opt/zoneinfo/old/zoneinfo/Japan", Some("Japan")),
         ("/usr/share/zoneinfo/", Some("")),
         ("/usr/share/zoneinfo", None),
         ("", None),
      ] {
         assert_eq!(within_zones(path), zone, "{path}");
      }
   }

   #[cfg(windows)]
   #[test]
   fn only_the_zones_discord_lacks_are_named() {
      assert_eq!(
         discord_lacks("Kamchatka Standard Time"),
         Some("Asia/Kamchatka")
      );
      assert_eq!(discord_lacks("W. Europe Standard Time"), None);
      assert_eq!(discord_lacks(""), None);
      assert!(missing().is_ok());
   }
}
