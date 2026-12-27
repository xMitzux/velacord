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

   let mut zone = Zone {
      rules:  [0; 43],
      name:   [0; 128],
      no_dst: 0,
   };
   if unsafe { GetDynamicTimeZoneInformation(&raw mut zone) } == u32::MAX {
      return Err(std::io::Error::last_os_error().to_string());
   }
   let name = zone
      .name
      .split(|unit| *unit == 0)
      .next()
      .unwrap_or_default();
   Ok(discord_lacks(&String::from_utf16_lossy(name)).map(str::to_owned))
}

#[cfg(windows)]
fn discord_lacks(windows_name: &str) -> Option<&'static str> {
   Some(match windows_name.strip_suffix(" Standard Time")? {
      "Alberta" => "America/Edmonton",
      "British Columbia" => "America/Vancouver",
      "Manitoba" => "America/Winnipeg",
      "Mid-Atlantic" => "Etc/GMT+2",
      "Kamchatka" => "Asia/Kamchatka",
      _ => return None,
   })
}

#[cfg(target_os = "macos")]
const fn missing() -> Result<Option<String>, String> {
   Ok(None)
}

#[cfg(target_os = "linux")]
fn missing() -> Result<Option<String>, String> {
   use std::fs;

   const CHOSEN: &str = "/etc/localtime";

   let direct = fs::read_link(CHOSEN).ok();
   if direct.is_some_and(|link| within_zones(&link.to_string_lossy()).is_some()) {
      return Ok(None);
   }
   let file = fs::canonicalize(CHOSEN).map_err(|err| format!("{CHOSEN}: {err}"))?;
   let file = file.to_string_lossy();
   match within_zones(&file) {
      Some(zone) if !zone.is_empty() => Ok(Some(zone.to_owned())),
      _ => Err(format!("{CHOSEN} leads to {file}, which names no zone")),
   }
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
      assert_eq!(
         within_zones("/usr/share/zoneinfo/Europe/Berlin"),
         Some("Europe/Berlin")
      );
      assert_eq!(within_zones("../usr/share/zoneinfo/UTC"), Some("UTC"));
      assert_eq!(within_zones("/etc/my-zone"), None);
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
