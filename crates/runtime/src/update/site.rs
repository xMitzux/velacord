use std::{
   collections::BTreeMap,
   sync::Mutex,
};

use serde::Deserialize;

use super::{
   Update,
   VERSION,
   channel::{
      Channel,
      channel,
   },
};
use crate::{
   WASM_START,
   fetch,
   repos::sha256,
   seal,
   shared::held,
   signing::{
      KEYS,
      signed_by,
   },
};

const RELEASES: &str = "https://github.com/xMitzux/velacord-releases/releases/latest/download/";

static HASHES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

type Crcs = BTreeMap<String, u32>;

#[derive(Deserialize)]
pub(crate) struct Site {
   pub(super) loader:          String,
   wasm_plugins:               Crcs,
   #[serde(default)]
   sha256:                     BTreeMap<String, String>,
   #[serde(rename = "loader_crcs", default)]
   pub(super) core_sums:       Crcs,
   #[serde(default)]
   pub(super) launcher_crcs:   Crcs,
   #[serde(default)]
   pub(super) discord_loaders: BTreeMap<String, CoreForDiscord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CoreForDiscord {
   pub release: String,
   pub version: String,
}

impl Site {
   fn parse(list: &[u8]) -> Result<Self, String> {
      serde_json::from_slice(list).map_err(|error| format!("version.json: {error}"))
   }

   pub(crate) fn fetch() -> Result<Self, String> {
      let folder = channel().assets();
      let list = fetch::get(&format!("{folder}version.json")).map_err(|error| error.to_string())?;
      let signature = fetch::get(&format!("{folder}version.sig"));
      let signature = signature.map_err(|error| format!("version.sig: {error}"))?;
      signed_by(&KEYS, &list, &signature)?;
      let site = Self::parse(&list)?;
      held(&HASHES).clone_from(&site.sha256);
      Ok(site)
   }

   pub(crate) fn lists(&self, name: &str) -> bool {
      self.find(name).is_some()
   }

   pub(super) fn find(&self, name: &str) -> Option<Asset> {
      let crc = *self.wasm_plugins.get(name)?;
      Some(Asset::new(name, Some(crc)))
   }
}

pub(super) struct Asset {
   file:           String,
   pub(super) crc: Option<u32>,
}

impl Asset {
   fn new(name: &str, crc: Option<u32>) -> Self {
      let file = format!("{name}.wasm");
      Self { file, crc }
   }

   pub(super) fn of(update: &Update, name: &str) -> Self {
      let crc = update.plugin_sums.get(name).copied();
      Self::new(name, crc)
   }

   pub(super) fn download(&self) -> Result<Vec<u8>, String> {
      let bytes = get(&self.file, &asset_url(&self.file))?;
      check_kind(&self.file, WASM_START, &bytes)?;
      check(&self.file, self.crc, &bytes)?;
      Ok(bytes)
   }
}

fn asset_url(file: &str) -> String {
   format!("{}plugins/{file}", channel().assets())
}

pub(super) fn get(file: &str, url: &str) -> Result<Vec<u8>, String> {
   fetch::get(url).map_err(|error| format!("download {file}: {error}"))
}

fn check_kind(file: &str, magic: &[u8], bytes: &[u8]) -> Result<(), String> {
   let is_sealed_plugin = || magic == WASM_START && seal::is_sealed(bytes);
   if bytes.starts_with(magic) || is_sealed_plugin() {
      return Ok(());
   }
   Err(format!("{file} arrived different from what the site says"))
}

pub(super) fn check(file: &str, crc: Option<u32>, bytes: &[u8]) -> Result<(), String> {
   let actual = crc32fast::hash(bytes);
   if let Some(expected) = crc
      && expected != actual
   {
      return Err(format!(
         "{file} has the CRC {actual:#x}, it should be {expected:#x}"
      ));
   }
   let actual = sha256(bytes);
   if is_listed(file, &actual) == Some(true) {
      return Ok(());
   }
   Site::fetch()?;
   match is_listed(file, &actual) {
      Some(true) => Ok(()),
      Some(false) => Err(format!("SHA-256 mismatch for {file}")),
      None => Err(format!("{file} is not listed in the signed version.json")),
   }
}

fn is_listed(file: &str, sha256: &str) -> Option<bool> {
   let hashes = held(&HASHES);
   let listed = hashes.get(file)?;
   Some(listed.eq_ignore_ascii_case(sha256))
}

pub fn load_verified(file: &str, magic: &[u8], crc: u32) -> Result<Vec<u8>, String> {
   download_from(&asset_url(file), file, magic, crc)
}

pub fn load_released(file: &str, magic: &[u8], crc: u32) -> Result<Vec<u8>, String> {
   download_from(&format!("{RELEASES}{file}"), file, magic, crc)
}

fn download_from(url: &str, file: &str, magic: &[u8], crc: u32) -> Result<Vec<u8>, String> {
   let bytes = get(file, url)?;
   check_kind(file, magic, &bytes)?;
   check(file, Some(crc), &bytes)?;
   Ok(bytes)
}

pub fn download_core(
   update: &Update,
   version: &str,
   file: &str,
   magic: &[u8],
) -> Result<Vec<u8>, String> {
   let bytes = get(file, &asset_url(file))?;
   if !bytes.starts_with(magic) {
      return Err(format!("{file} arrived, but it isn't a loader"));
   }
   check_loader(file, version, &bytes, update)?;
   Ok(bytes)
}

fn check_loader(file: &str, version: &str, bytes: &[u8], update: &Update) -> Result<(), String> {
   let marker = format!("phoenix-version:{version};");
   let mut places = bytes.windows(marker.len());
   if !places.any(|place| place == marker.as_bytes()) {
      return Err(format!("{version} has no version mark inside"));
   }
   let crc = update.core_sums.get(file);
   let crc = crc.ok_or_else(|| format!("{file} has no CRC-32 in version.json"))?;
   check(file, Some(*crc), bytes)
}

pub(super) fn is_wanted(loader: &str, running: &str, channel: Channel) -> bool {
   let switches = Channel::belonging_to_version(running) != channel;
   loader > running || (switches && loader != running)
}

pub(super) fn is_newer(loader: &str, channel: Channel) -> bool {
   is_wanted(loader, VERSION, channel)
}

#[cfg(test)]
mod tests {
   use std::{
      env,
      fs,
      path::PathBuf,
   };

   use super::*;

   fn list(file: &str, bytes: &[u8]) -> Option<u32> {
      held(&HASHES).insert(file.to_owned(), sha256(bytes));
      Some(crc32fast::hash(bytes))
   }

   #[test]
   fn a_list_from_before_the_newer_fields_is_read() {
      let old = Site::parse(br#"{"loader": "1", "wasm_plugins": {"a": 1}}"#).unwrap();
      assert!(old.lists("a") && !old.lists("b"));
      assert!(old.discord_loaders.is_empty() && old.launcher_crcs.is_empty());
      for broken in [r#"{"wasm_plugins": {}}"#, r#"{"loader": "1"}"#, "[]", ""] {
         assert!(Site::parse(broken.as_bytes()).is_err(), "{broken}");
      }
   }

   #[test]
   fn the_whole_list_is_read() {
      let site = Site::parse(
         br#"{
            "loader": "2026.12.09.1200-abcdef0",
            "launcher_crcs": { "velacord-linux.sh": 42 },
            "plugins": {},
            "wasm_plugins": { "one": 3 },
            "sha256": { "one.wasm": "ab" },
            "discord_loaders": {
               "0.1.0.2498": { "release": "v0.7.1", "version": "2026.12.06", "crcs": { "x": 1 } }
            }
         }"#,
      )
      .unwrap();
      assert_eq!(site.launcher_crcs["velacord-linux.sh"], 42);
      assert_eq!(site.sha256["one.wasm"], "ab");
      let loader = &site.discord_loaders["0.1.0.2498"];
      assert_eq!([&*loader.release, &*loader.version], [
         "v0.7.1",
         "2026.12.06"
      ]);
      let find = |name| site.find(name).map(|asset| (asset.file, asset.crc));
      assert_eq!(find("one"), Some(("one.wasm".to_owned(), Some(3))));
      assert_eq!(find("none"), None);
   }

   #[test]
   fn older_loaders_are_wanted_only_after_a_change_of_channel() {
      const RUNNING: &str = "2026.12.07.1200-abc1234";
      const EARLY: &str = "2026.12.07.1200-abc1234-pre.42";
      let (newer, older) = ("2026.12.08.0900-def5678", "2026.12.01.0900-0123456");
      let (stable, early) = (Channel::Stable, Channel::Prerelease);
      let cases = [
         (newer, RUNNING, stable, true),
         (older, RUNNING, stable, false),
         (RUNNING, RUNNING, stable, false),
         (newer, RUNNING, early, true),
         (older, RUNNING, early, true),
         (RUNNING, RUNNING, early, false),
         (older, EARLY, early, false),
         (older, EARLY, stable, true),
         ("", RUNNING, stable, false),
      ];
      for (loader, running, channel, wanted) in cases {
         assert_eq!(
            is_wanted(loader, running, channel),
            wanted,
            "{loader} {running} {channel:?}"
         );
      }
   }

   #[test]
   fn only_what_the_signed_list_names_is_taken() {
      let script = b"#!/bin/sh\necho hi\n";
      let crc = list("a.sh", script);
      let wrong = crc.map(|crc| crc ^ 1);
      assert!(check("a.sh", crc, script).is_ok());
      assert!(check("a.sh", None, script).is_ok());
      assert!(check("a.sh", wrong, script).is_err());
      assert!(check("unlisted.sh", crc, script).is_err());
      assert!(check_kind("a.sh", b"#!/bin/sh", script).is_ok());
      assert!(check_kind("a.sh", b"MZ", script).is_err());
   }

   #[test]
   fn a_sealed_plugin_is_taken_as_it_was_sent() {
      let plain = b"\0asm\x0d\0\x01\0a plugin body long enough to span a block".to_vec();
      let sealed = seal::seal(&plain, [3; 16]);
      let crc = list("p.wasm", &sealed);
      assert!(check_kind("p.wasm", WASM_START, &sealed).is_ok());
      assert!(check("p.wasm", crc, &sealed).is_ok());
      assert!(check("p.wasm", crc, &plain).is_err());
      assert!(check_kind("p.dll", b"MZ", &sealed).is_err());
      assert_eq!(seal::open(sealed), plain);
   }

   #[test]
   fn a_loader_names_its_version() {
      const FILE: &str = "phoenix-windows-x86_64.dll";
      let dll = b"MZ...phoenix-version:2026.1-abc;...";
      let crc = list(FILE, dll).unwrap();
      let with = |crc| {
         Update {
            core_sums: [(FILE.to_owned(), crc)].into(),
            ..Update::default()
         }
      };
      assert!(check_loader(FILE, "2026.1-abc", dll, &with(crc)).is_ok());
      assert!(check_loader(FILE, "2026.2-def", dll, &with(crc)).is_err());
      assert!(check_loader(FILE, "2026.1-abc", dll, &with(crc ^ 1)).is_err());
      assert!(check_loader("libphoenix.so", "2026.1-abc", dll, &with(crc)).is_err());
   }

   const TEST_KEY: [u8; 32] = [
      0xEA, 0xAD, 0x8A, 0xA4, 0x1C, 0x73, 0xD8, 0xFC, 0xBF, 0xA2, 0x14, 0x1E, 0x52, 0x21, 0x53,
      0x54, 0x98, 0x1B, 0x96, 0x2C, 0x3A, 0x20, 0xBF, 0x92, 0xFE, 0x76, 0x4E, 0xB1, 0x90, 0x93,
      0xEA, 0xB5,
   ];
   const SIGNED: &[u8] = b"{\"loader\":\"test\",\"plugins\":{}}\n";
   const SIGNATURE: &[u8] =
      b"JWgtrYsDq+PYMD4rs3p2mgrYelLLtcv/bJ3QFESPgOMXyPwZ0zLtTOCX//i/t6pByrSVnIBx3x44FBEXq1QJDA==\n";

   #[test]
   fn a_changed_or_foreign_list_is_refused() {
      assert!(signed_by(&[KEYS[0], TEST_KEY], SIGNED, SIGNATURE).is_ok());
      assert!(signed_by(&KEYS, SIGNED, SIGNATURE).is_err());
      let mut changed = SIGNED.to_vec();
      changed[11] = b'x';
      assert!(signed_by(&[TEST_KEY], &changed, SIGNATURE).is_err());
      for signature in ["", "not base64!", "AAAA"] {
         assert!(signed_by(&[TEST_KEY], SIGNED, signature.as_bytes()).is_err());
      }
   }

   #[test]
   fn release_output_verifies() {
      let Some(folder) = env::var_os("VELACORD_RELEASE_SITE").map(PathBuf::from) else {
         return;
      };
      let read = |file: &str| fs::read(folder.join(file)).unwrap();
      let (mut body, signature) = (read("version.json"), read("version.sig"));
      signed_by(&KEYS, &body, &signature).unwrap();
      for (file, listed) in Site::parse(&body).unwrap().sha256 {
         if let Ok(bytes) = fs::read(folder.join("plugins").join(&file)) {
            assert_eq!(sha256(&bytes), listed, "{file}");
         }
      }
      let middle = body.len() / 2;
      body[middle] ^= 1;
      assert!(signed_by(&KEYS, &body, &signature).is_err());
   }
}
