use sha2::Digest as _;

use crate::{
   json::Json,
   trouble::Result,
};

pub const LAUNCHER: &str = if cfg!(target_arch = "aarch64") {
   "velacord-windows-aarch64.exe"
} else {
   "velacord-windows-x86_64.exe"
};
pub const LOADER: &str = if cfg!(target_arch = "aarch64") {
   "phoenix-windows-aarch64.dll"
} else {
   "phoenix-windows-x86_64.dll"
};
const COMPUTER: &str = if cfg!(target_arch = "aarch64") {
   "windows-aarch64"
} else {
   "windows-x86_64"
};

#[derive(Clone, Copy)]
pub struct List<'a>(Json<'a>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seal<'a> {
   pub crc: u32,
   pub sha: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Loader<'a> {
   pub url:     String,
   pub version: &'a str,
   pub seal:    Seal<'a>,
}

impl<'a> List<'a> {
   pub const fn new(manifest: &'a str) -> Self {
      Self(Json::new(manifest))
   }

   pub fn newest(self) -> Option<&'a str> {
      self.0.at(&["loader"])?.text()
   }

   pub fn launcher(self) -> Option<Seal<'a>> {
      Some(Seal {
         crc: self.0.at(&["launcher_crcs", LAUNCHER])?.number()?,
         sha: self.sha(LAUNCHER)?,
      })
   }

   pub fn loader_for(self, build: Option<&str>, site: &str, channel: &str) -> Result<Loader<'a>> {
      if let Some((version, crc, file)) = build.and_then(|build| self.older_loader(build)) {
         let sha = self
            .sha(&file)
            .ok_or("the older loader has no SHA-256 in version.json")?;
         return Ok(Loader {
            url: format!("{site}/{file}"),
            version,
            seal: Seal { crc, sha },
         });
      }
      let version = self.newest().ok_or("there's no loader in version.json")?;
      let crc = self
         .0
         .at(&["loader_crcs", LOADER])
         .and_then(Json::number)
         .ok_or("the loader has no CRC-32 in version.json")?;
      let sha = self
         .sha(LOADER)
         .ok_or("the loader has no SHA-256 in version.json")?;
      Ok(Loader {
         url: format!("{channel}/plugins/{LOADER}"),
         version,
         seal: Seal { crc, sha },
      })
   }

   fn older_loader(self, build: &str) -> Option<(&'a str, u32, String)> {
      let entry = self.0.at(&["discord_loaders", build])?;
      let release = entry.at(&["release"])?.text()?;
      let version = entry.at(&["version"])?.text()?;
      let crc = entry.at(&["crcs", COMPUTER])?.number()?;

      let numbers = release.strip_prefix('v')?;
      let plain_release = only(numbers, |byte| byte.is_ascii_digit() || byte == b'.');
      let plain_version = only(version, |byte| {
         byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-')
      });
      (plain_release && plain_version)
         .then(|| (version, crc, format!("loaders/{release}/{LOADER}")))
   }

   fn sha(self, file: &str) -> Option<&'a str> {
      let sha = self.0.at(&["sha256", file])?.text()?;
      (sha.len() == 64 && only(sha, |byte| byte.is_ascii_hexdigit())).then_some(sha)
   }
}

fn only(text: &str, allowed: impl Fn(u8) -> bool) -> bool {
   !text.is_empty() && text.bytes().all(allowed)
}

impl Seal<'_> {
   pub fn is_program(self, bytes: &[u8]) -> bool {
      bytes.starts_with(b"MZ") && self.fits(bytes)
   }

   pub fn is_our_core(self, bytes: &[u8]) -> bool {
      const MARK: &[u8] = b"phoenix-version:";
      self.is_program(bytes) && bytes.windows(MARK.len()).any(|part| part == MARK)
   }

   pub fn fits(self, bytes: &[u8]) -> bool {
      crc32fast::hash(bytes) == self.crc && self.sha.eq_ignore_ascii_case(&sha(bytes))
   }
}

fn sha(bytes: &[u8]) -> String {
   sha2::Sha256::digest(bytes)
      .iter()
      .map(|byte| format!("{byte:02x}"))
      .collect()
}

pub fn goes_back(listed: &str, installed: &str) -> bool {
   match (built(listed), built(installed)) {
      (Some(listed), Some(installed)) => listed < installed,
      _ => false,
   }
}

fn built(version: &str) -> Option<[u32; 4]> {
   let date = version.split('-').next()?.split('.');
   let parts = date
      .map(|part| part.parse().ok())
      .collect::<Option<Vec<_>>>()?;
   parts.try_into().ok()
}

#[cfg(test)]
pub mod tests {
   use super::*;

   pub fn seal<'a>(bytes: &[u8], sha: &'a str) -> Seal<'a> {
      Seal {
         crc: crc32fast::hash(bytes),
         sha,
      }
   }

   pub fn sha_of(bytes: &[u8]) -> String {
      sha(bytes)
   }

   fn manifest(release: &str, version: &str) -> String {
      let (one, two) = ("1a".repeat(32), "2B".repeat(32));
      format!(
         r#"{{
  "loader": "2026.12.09.1200-abcdef0",
  "loader_crcs": {{"{LOADER}": 11}},
  "launcher_crcs": {{"velacord-linux.sh": 7, "{LAUNCHER}": 3735928559}},
  "plugins": {{"loader": 3, "{LOADER}": 9}},
  "discord_loaders": {{
    "0.1.0.2383": {{
      "release": "{release}", "version": "{version}",
      "crcs": {{"linux-x86_64": 1, "{COMPUTER}": 22}}
    }},
    "0.1.0.2498": {{"release": "v0.7.1", "version": "1", "crcs": {{"linux-x86_64": 33}}}}
  }},
  "sha256": {{"{LOADER}": "{one}", "{LAUNCHER}": "{two}", "loaders/v0.6.2/{LOADER}": "{one}"}}
}}"#
      )
   }

   #[test]
   fn a_mapped_discord_gets_its_older_loader_and_every_other_the_newest() {
      let text = manifest("v0.6.2", "2026.12.02.2308-0123456");
      let sha = "1a".repeat(32);
      let list = List::new(&text);
      let newest = Loader {
         url:     format!("https://a.test/prerelease/plugins/{LOADER}"),
         version: "2026.12.09.1200-abcdef0",
         seal:    Seal { crc: 11, sha: &sha },
      };
      let pick = |build| list.loader_for(build, "https://a.test", "https://a.test/prerelease");
      assert_eq!(pick(Some("0.1.0.2383")).unwrap(), Loader {
         url:     format!("https://a.test/loaders/v0.6.2/{LOADER}"),
         version: "2026.12.02.2308-0123456",
         seal:    Seal { crc: 22, sha: &sha },
      });
      for other in [
         None,
         Some("0.1.0.2498"),
         Some("0.1.0"),
         Some("2.0.102170"),
         Some(""),
      ] {
         assert_eq!(pick(other).unwrap(), newest, "{other:?}");
      }
      assert_eq!(
         list.launcher(),
         Some(Seal {
            crc: 0xDEAD_BEEF,
            sha: &"2B".repeat(32),
         })
      );
   }

   #[test]
   fn a_list_with_a_path_or_a_gap_is_refused() {
      for (release, version) in [
         ("v0.6.2/../..", "1"),
         ("v", "1"),
         ("0.6.2", "1"),
         ("v0.6.2", "a/b"),
         ("v0.6.2", ""),
      ] {
         let text = manifest(release, version);
         let loader = List::new(&text)
            .loader_for(Some("0.1.0.2383"), "https://a.test", "https://a.test")
            .unwrap();
         assert_eq!(
            loader.version, "2026.12.09.1200-abcdef0",
            "{release} {version}"
         );
      }

      let whole = manifest("v0.6.2", "1");
      let one = "1a".repeat(32);
      for (from, to) in [
         ("\"loader\": \"2026", "\"other\": \"2026"),
         ("\"loader_crcs\"", "\"other_crcs\""),
         ("\"sha256\"", "\"sha1\""),
         (one.as_str(), "zz"),
      ] {
         let text = whole.replace(from, to);
         assert!(
            List::new(&text)
               .loader_for(None, "https://a.test", "https://a.test")
               .is_err(),
            "{from}"
         );
      }
      assert_eq!(List::new("{}").newest(), None);
      assert_eq!(List::new("{\"loader\": 1}").newest(), None);
      assert_eq!(
         List::new(&whole.replace("3735928559", "\"x\"")).launcher(),
         None
      );
   }

   #[test]
   fn the_same_checksum_alone_is_not_enough() {
      let real = b"MZ phoenix-version:1; real";
      let fake = b"MZ phoenix-version:1; fake";
      let sha = sha(real);
      assert_eq!(
         self::sha(b"abc"),
         "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
      );
      assert!(seal(real, &sha).is_our_core(real));
      assert!(seal(real, &sha.to_uppercase()).is_our_core(real));
      assert!(!seal(fake, &sha).is_program(fake));
      assert!(!seal(fake, &sha).is_program(real));
      let page = b"<html> phoenix-version:1";
      assert!(!seal(page, &self::sha(page)).is_program(page));
      let program = b"MZ something else";
      assert!(seal(program, &self::sha(program)).is_program(program));
      assert!(!seal(program, &self::sha(program)).is_our_core(program));
   }

   #[test]
   fn only_an_earlier_date_goes_back() {
      let now = "2026.12.22.0125-2170f9890";
      for older in ["2026.12.21.0209-dc814c163", "2026.12.22.0037-388857adc"] {
         assert!(goes_back(older, now), "{older}");
         assert!(!goes_back(now, older), "{older}");
      }
      assert!(!goes_back(now, now));
      for unknown in ["", "dev", "1", "2026.12.21", "2026.12.21.0209.1-x"] {
         assert!(!goes_back("2025.01.01.0000-a", unknown), "{unknown}");
         assert!(!goes_back(unknown, now), "{unknown}");
      }
   }
}
