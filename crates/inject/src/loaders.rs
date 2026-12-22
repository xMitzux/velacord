#[derive(Debug, PartialEq, Eq)]
pub struct Mapped<'a> {
   pub release: &'a str,
   pub version: &'a str,
   pub crc:     u32,
}

pub fn mapped<'a>(manifest: &'a str, build: &str, platform: &str) -> Option<Mapped<'a>> {
   let map = object_after(manifest, "\"discord_loaders\"")?;
   let entry = object_after(map, &format!("\"{build}\""))?;
   let crcs = object_after(entry, "\"crcs\"")?;
   let release = string_after(entry, "\"release\"")?;
   let version = string_after(entry, "\"version\"")?;
   let tag = release.strip_prefix('v')?;
   if tag.is_empty()
      || !tag
         .bytes()
         .all(|byte| byte.is_ascii_digit() || byte == b'.')
   {
      return None;
   }
   if version.is_empty()
      || !version
         .bytes()
         .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
   {
      return None;
   }
   let crc = value_after(crcs, &format!("\"{platform}\""))?;
   let end = crc.find(|c: char| !c.is_ascii_digit()).unwrap_or(crc.len());
   Some(Mapped {
      release,
      version,
      crc: crc[..end].parse().ok()?,
   })
}

pub fn pinned<'a>(pins: &'a str, platform: &str) -> Option<&'a str> {
   let distros = object_after(pins, "\"distros\"")?;
   let entry = object_after(distros, &format!("\"{platform}\""))?;
   let version = own_string(entry, "\"version\"")?;
   parts(version).map(|_| version)
}

pub fn older(build: &str, pin: &str) -> bool {
   matches!((parts(build), parts(pin)), (Some(build), Some(pin)) if build < pin)
}

pub fn listed_sha<'a>(manifest: &'a str, file: &str) -> Option<&'a str> {
   let listed = string_after(object_after(manifest, "\"sha256\"")?, &format!("\"{file}\""))?;
   (listed.len() == 64 && listed.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(listed)
}

pub fn older_release(listed: &str, installed: &str) -> bool {
   let date = |version: &str| parts(version.split('-').next()?).filter(|parts| parts.len() == 4);
   matches!((date(listed), date(installed)), (Some(listed), Some(installed)) if listed < installed)
}

fn parts(version: &str) -> Option<Vec<u32>> {
   version.split('.').map(|part| part.parse().ok()).collect()
}

fn own_string<'a>(body: &'a str, key: &str) -> Option<&'a str> {
   let mut depth = 0u32;
   let mut quoted = false;
   let mut escaped = false;
   for (at, byte) in body.bytes().enumerate() {
      match byte {
         _ if escaped => escaped = false,
         b'\\' if quoted => escaped = true,
         b'"' if !quoted && depth == 0 => {
            if body[at..].starts_with(key)
               && let Some(found) = string_after(&body[at..], key)
            {
               return Some(found);
            }
            quoted = true;
         },
         b'"' => quoted = !quoted,
         b'{' if !quoted => depth += 1,
         b'}' if !quoted => depth = depth.checked_sub(1)?,
         _ => {},
      }
   }
   None
}

fn value_after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
   let rest = &text[text.find(key)? + key.len()..];
   Some(rest.trim_start().strip_prefix(':')?.trim_start())
}

fn string_after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
   let rest = value_after(text, key)?.strip_prefix('"')?;
   rest.get(..rest.find('"')?)
}

fn object_after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
   let body = value_after(text, key)?.strip_prefix('{')?;
   let mut depth = 0u32;
   let mut quoted = false;
   let mut escaped = false;
   for (at, byte) in body.bytes().enumerate() {
      match byte {
         _ if escaped => escaped = false,
         b'\\' if quoted => escaped = true,
         b'"' => quoted = !quoted,
         b'{' if !quoted => depth += 1,
         b'}' if !quoted => {
            if depth == 0 {
               return body.get(..at);
            }
            depth -= 1;
         },
         _ => {},
      }
   }
   None
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn reads_listed_hashes() {
      let hash = "0a".repeat(32);
      let manifest = format!(
         r#"{{"loader_crcs": {{"a.dll": 1}}, "sha256": {{"a.dll": "{hash}", "short": "ab", "bad": "{}"}}}}"#,
         "zz".repeat(32)
      );
      assert_eq!(listed_sha(&manifest, "a.dll"), Some(hash.as_str()));
      assert_eq!(listed_sha(&manifest, "short"), None);
      assert_eq!(listed_sha(&manifest, "bad"), None);
      assert_eq!(listed_sha(&manifest, "b.dll"), None);
      assert_eq!(listed_sha(r#"{"loader_crcs": {"a.dll": 1}}"#, "a.dll"), None);
   }

   #[test]
   fn knows_an_older_release() {
      assert!(older_release("2026.12.21.0209-dc814c163", "2026.12.22.0125-2170f9890"));
      assert!(older_release("2026.12.22.0037-388857adc", "2026.12.22.0125-2170f9890"));
      assert!(!older_release("2026.12.22.0125-2170f9890", "2026.12.22.0125-2170f9890"));
      assert!(!older_release("2027.01.02.0900-abcdef0", "2026.12.22.0125-2170f9890"));
      assert!(!older_release("2026.12.21.0209-dc814c163", ""));
      assert!(!older_release("2026.12.21.0209-dc814c163", "dev"));
      assert!(!older_release("dev", "2026.12.22.0125-2170f9890"));
   }

   const MANIFEST: &str = r#"{
  "loader": "2026.12.09.1200-abcdef0",
  "loader_crcs": {
    "phoenix-windows-x86_64.dll": 11
  },
  "plugins": {
    "a{b": 3
  },
  "discord_loaders": {
    "0.1.0.2383": {
      "release": "v0.6.2",
      "version": "2026.12.02.2308-0123456",
      "crcs": {
        "linux-x86_64": 1,
        "windows-x86_64": 22
      }
    },
    "0.1.0.2498": {
      "release": "v0.7.1",
      "version": "2026.12.06.1934-bb475f2",
      "crcs": {
        "windows-aarch64": 33
      }
    }
  }
}"#;

   #[test]
   fn finds_a_mapped_build() {
      assert_eq!(
         mapped(MANIFEST, "0.1.0.2383", "windows-x86_64"),
         Some(Mapped {
            release: "v0.6.2",
            version: "2026.12.02.2308-0123456",
            crc:     22,
         })
      );
      assert_eq!(
         mapped(MANIFEST, "0.1.0.2498", "windows-aarch64").map(|found| found.release),
         Some("v0.7.1")
      );
   }

   #[test]
   fn leaves_other_builds_to_the_newest_loader() {
      assert_eq!(mapped(MANIFEST, "0.1.0.2600", "windows-x86_64"), None);
      assert_eq!(mapped(MANIFEST, "0.1.0.2498", "windows-x86_64"), None);
      assert_eq!(mapped(MANIFEST, "0.1.0", "windows-x86_64"), None);
      assert_eq!(
         mapped(
            r#"{"loader": "1", "loader_crcs": {}}"#,
            "0.1.0.2383",
            "windows-x86_64"
         ),
         None
      );
      assert_eq!(
         mapped(r#"{"discord_loaders": {}}"#, "0.1.0.2383", "windows-x86_64"),
         None
      );
   }

   const PINS: &str = r#"{
  "desktop": {
    "windows": "2.0.100825"
  },
  "distros": {
    "windows-x86_64": {
      "previous": {
        "version": "0.1.0.2498",
        "size": 2
      },
      "url": "https://example.invalid/version",
      "version": "2.0.100825",
      "size": 1
    },
    "windows-aarch64": {
      "version": "2.0.bad"
    }
  }
}"#;

   #[test]
   fn reads_a_platforms_pin() {
      assert_eq!(pinned(PINS, "windows-x86_64"), Some("2.0.100825"));
      assert_eq!(pinned(PINS, "windows-aarch64"), None);
      assert_eq!(pinned(PINS, "linux-x86_64"), None);
      assert_eq!(pinned(&PINS[..PINS.len() / 2], "windows-x86_64"), None);
      assert_eq!(pinned(MANIFEST, "windows-x86_64"), None);
   }

   #[test]
   fn compares_discord_builds() {
      assert!(older("0.1.0.2498", "2.0.100825"));
      assert!(older("2.0.100824", "2.0.100825"));
      assert!(!older("2.0.100825", "2.0.100825"));
      assert!(!older("2.0.100826", "2.0.100825"));
      assert!(!older("", "2.0.100825"));
      assert!(!older("0.1.0.2498", "2.0.x"));
   }

   #[test]
   fn refuses_paths_in_a_release_or_version() {
      let bad_release = MANIFEST.replace("v0.6.2", "v0.6.2/../..");
      assert_eq!(mapped(&bad_release, "0.1.0.2383", "windows-x86_64"), None);
      let bad_version = MANIFEST.replace("2026.12.02.2308-0123456", "a/b");
      assert_eq!(mapped(&bad_version, "0.1.0.2383", "windows-x86_64"), None);
      assert_eq!(
         mapped(
            &MANIFEST[..MANIFEST.len() / 2],
            "0.1.0.2498",
            "windows-aarch64"
         ),
         None
      );
   }
}
