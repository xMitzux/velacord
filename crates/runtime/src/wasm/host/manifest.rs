use wasmparser::{
   BinaryReaderError,
   ComponentTypeRef,
   Parser,
   Payload,
};

use super::WasmError;
use crate::{
   Header,
   PluginSystems,
   permissions::{
      Permission,
      Permissions,
   },
};

const SECTION: &str = "velacord:manifest";
const OLD_INTERFACE: &str = "velacord:plugin/";

#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub(super) struct Manifest {
   pub(super) platform: PluginSystems,
   min_velacord:        Option<String>,
   restart:             bool,
   enabled:             Option<bool>,
   version:             Option<String>,
   author:              Option<String>,
   description:         Option<String>,
   risk:                Option<String>,
}

impl Manifest {
   fn read(bytes: &[u8]) -> Option<Self> {
      for part in Parser::new(0).parse_all(bytes) {
         if let Payload::CustomSection(section) = part.ok()?
            && section.name() == SECTION
         {
            return serde_json::from_slice(section.data()).ok();
         }
      }
      None
   }

   pub(super) fn checked(name: &str, bytes: &[u8]) -> Result<Self, WasmError> {
      let manifest = Self::read(bytes)
         .ok_or_else(|| WasmError::of(name, "its velacord:manifest can't be read as JSON"))?;
      let min = manifest
         .min_velacord
         .as_deref()
         .filter(|_| manifest.platform.supported());
      match min {
         Some(min) if crate::update::outdated(min) => {
            Err(WasmError::of(
               name,
               format!("it only runs on Velacord {min} and newer"),
            ))
         },
         _ => Ok(manifest),
      }
   }

   const fn off_by_default(&self) -> bool {
      matches!(self.enabled, Some(false))
   }

   pub(super) fn wanted(&self, chosen: Option<bool>) -> bool {
      chosen.unwrap_or(!self.off_by_default())
   }

   pub(super) fn header(self) -> Header {
      Header {
         default_off:  self.off_by_default(),
         platform:     self.platform,
         description:  self.description,
         risk:         self.risk.filter(|risk| !risk.trim().is_empty()),
         version:      self.version,
         author:       self.author,
         min_velacord: self.min_velacord,
         restart:      self.restart,
      }
   }
}

#[must_use]
pub fn version_in(bytes: &[u8]) -> Option<String> {
   Manifest::read(bytes)?.version
}

pub(crate) fn min_velacord(bytes: &[u8]) -> Option<String> {
   Manifest::read(bytes)?.min_velacord
}

pub(super) fn needs(import: &str) -> Option<Option<Permission>> {
   let interface = import.strip_prefix("velacord:api/")?;
   let (interface, _) = interface.split_once('@').unwrap_or((interface, ""));
   let permission = match interface {
      "events" | "past" => Permission::Gateway,
      "events-edit" => Permission::Rewrite,
      "wire" => Permission::Outgoing,
      "rest" => Permission::DiscordRead,
      "rest-edit" => Permission::DiscordWrite,
      "typing" => Permission::Messages,
      "web" => Permission::Http,
      "sound" => Permission::Audio,
      "travel" => Permission::Navigation,
      "presence" => Permission::Presence,
      "calls" => Permission::Voice,
      "replay" => Permission::Recording,
      "share" => Permission::Sharing,
      "app" | "base" | "chat" | "commands" | "data" | "desktop" | "glass" | "lists"
      | "lock-screen" | "looks" | "marks" | "menus" | "options" | "pattern" | "screen"
      | "store" | "tweaks" | "view" => {
         return Some(None);
      },
      _ => return None,
   };
   Some(Some(permission))
}

pub fn rights_in(name: &str, bytes: &[u8]) -> Result<Permissions, WasmError> {
   let imports = own_imports(bytes).map_err(|err| WasmError::not_compiled(name, err))?;
   if imports
      .iter()
      .any(|import| import.starts_with(OLD_INTERFACE))
   {
      return Err(WasmError::Outdated(name.to_owned()));
   }
   let needed = imports.into_iter().filter_map(needs).flatten();
   Ok(Permissions(needed.collect()))
}

fn own_imports(bytes: &[u8]) -> Result<Vec<&str>, BinaryReaderError> {
   let mut inside = 0_usize;
   let mut names = Vec::new();
   for part in Parser::new(0).parse_all(bytes) {
      match part? {
         Payload::ModuleSection { .. } | Payload::ComponentSection { .. } => inside += 1,
         Payload::End(_) => inside = inside.saturating_sub(1),
         Payload::ComponentImportSection(imports) if inside == 0 => {
            for import in imports {
               let import = import?;
               if let ComponentTypeRef::Instance(_) = import.ty {
                  names.push(import.name.name);
               }
            }
         },
         _ => {},
      }
   }
   Ok(names)
}

#[cfg(test)]
pub(super) mod tests {
   use super::*;

   pub(in super::super) fn plugin_with(manifest: &str) -> Vec<u8> {
      let mut section = vec![u8::try_from(SECTION.len()).unwrap()];
      section.extend_from_slice(SECTION.as_bytes());
      section.extend_from_slice(manifest.as_bytes());
      let mut bytes = b"\0asm\x0d\0\x01\0\0".to_vec();
      bytes.push(u8::try_from(section.len()).expect("one byte is enough for a test"));
      bytes.append(&mut section);
      bytes
   }

   #[test]
   fn a_manifest_says_whether_it_starts_by_itself() {
      let read = |text: &str| Manifest::read(&plugin_with(text)).unwrap();
      assert!(read("{}").wanted(None));
      assert!(!read(r#"{"enabled":false}"#).wanted(None));
      assert!(read(r#"{"enabled":false}"#).wanted(Some(true)));
      assert!(!read(r#"{"enabled":true}"#).wanted(Some(false)));
      let header = read(r#"{"version":"1.2.0","restart":true,"enabled":false}"#).header();
      assert_eq!(header.version.as_deref(), Some("1.2.0"));
      assert!(header.restart && header.default_off);
   }

   #[test]
   fn only_a_plugin_that_names_a_risk_has_one() {
      let risk = |text: &str| Manifest::read(&plugin_with(text)).unwrap().header().risk;
      assert_eq!(risk(r#"{"warning":"Keeps notes on this PC"}"#), None);
      assert_eq!(risk(r#"{"risk":" "}"#), None);
      let told = risk(r#"{"warning":"Keeps notes","risk":"Discord may not like it"}"#);
      assert_eq!(told.as_deref(), Some("Discord may not like it"));
   }

   #[test]
   fn only_a_readable_manifest_counts() {
      assert!(Manifest::read(&plugin_with("not json")).is_none());
      assert!(Manifest::read(b"no wasm at all").is_none());
      let old = Manifest::checked("a", &plugin_with(r#"{"min-velacord":"9999.1.1"}"#));
      let old = old.err().map(|err| err.to_string());
      assert_eq!(
         old.as_deref(),
         Some("a: it only runs on Velacord 9999.1.1 and newer")
      );
      let foreign = plugin_with(r#"{"min-velacord":"9999.1.1","platform":"toaster"}"#);
      assert!(Manifest::checked("a", &foreign).is_ok());
   }

   pub(in super::super) fn importing(import: &str, manifest: &str) -> Vec<u8> {
      let name = [&[0, u8::try_from(import.len()).unwrap()], import.as_bytes()].concat();
      let types: &[u8] = &[7, 3, 1, 0x42, 0];
      let imports = [&[1], &*name, &[5, 0]].concat();
      let mut bytes = plugin_with(manifest);
      bytes.extend_from_slice(types);
      bytes.extend([10, u8::try_from(imports.len()).unwrap()]);
      bytes.extend(imports);
      bytes
   }

   #[test]
   fn interfaces_need_their_permission_whatever_their_version() {
      assert_eq!(
         needs("velacord:api/web@1.0.0"),
         Some(Some(Permission::Http))
      );
      assert_eq!(needs("velacord:api/web"), Some(Some(Permission::Http)));
      assert_eq!(needs("velacord:api/view@1.0.0"), Some(None));
      assert_eq!(needs("velacord:api/kitchen@1.0.0"), None);
      assert_eq!(needs("wasi:http/types@0.2.0"), None);
   }

   #[test]
   fn every_interface_a_plugin_can_call_is_known() {
      let worlds = include_str!("../../../../../api/worlds.wit").replace('\r', "");
      let world = worlds.split("world calls-out {").nth(1).unwrap();
      let calls = world.split('}').next().unwrap().split(';');
      let calls = calls.filter_map(|line| line.trim().strip_prefix("import "));
      let known = calls.map(|name| (name, needs(&format!("velacord:api/{name}@1.0.0"))));
      let known = known.collect::<Vec<_>>();
      assert_eq!(known.len(), 32);
      for (name, needed) in known {
         assert!(needed.is_some(), "{name}");
      }
   }

   #[test]
   fn a_plugin_for_the_old_interface_is_known_by_its_imports() {
      let web = importing("velacord:api/web@1.0.0", "{}");
      assert_eq!(rights_in("a", &web).unwrap().declared(), [Permission::Http]);
      let old = rights_in("a", &importing("velacord:plugin/http@0.1.0", "{}")).unwrap_err();
      assert_eq!(
         old.to_string(),
         "a: made for an older Velacord, it needs a new version"
      );
   }
}
