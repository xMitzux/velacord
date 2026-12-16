use std::{
   env,
   fs,
   path::PathBuf,
};

#[derive(Clone, Copy)]
#[allow(dead_code, reason = "each build script uses one kind")]
pub enum Kind {
   App,
   Dll,
}

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const RT_MANIFEST: u16 = 24;

struct Resource {
   kind: u16,
   id:   u16,
   data: Vec<u8>,
}

impl Resource {
   const fn new(kind: u16, id: u16, data: Vec<u8>) -> Self {
      Self { kind, id, data }
   }
}

pub fn embed(
   kind: Kind,
   file_name: &str,
   description: &str,
   manifest: Option<&str>,
   icon: Option<&[u8]>,
) {
   println!("cargo:rerun-if-changed=build.rs");
   println!("cargo:rerun-if-changed=../loader/winres.rs");
   if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
      return;
   }
   let version = env::var("CARGO_PKG_VERSION").expect("cargo sets CARGO_PKG_VERSION");
   let mut parts = [0u16; 4];
   for (part, text) in parts.iter_mut().zip(version.split('.')) {
      *part = text.parse().unwrap_or(0);
   }
   let version = format!("{}.{}.{}.{}", parts[0], parts[1], parts[2], parts[3]);
   let info = version_info(kind, parts, &[
      ("CompanyName", "Velacord"),
      ("FileDescription", description),
      ("FileVersion", &version),
      ("OriginalFilename", file_name),
      ("ProductName", "Velacord"),
      ("ProductVersion", &version),
   ]);

   let mut resources = icon.map(icons).unwrap_or_default();
   resources.push(Resource::new(RT_VERSION, 1, info));
   if let Some(manifest) = manifest {
      resources.push(Resource::new(RT_MANIFEST, 1, manifest.as_bytes().to_vec()));
   }

   let out = PathBuf::from(env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
   let link = match kind {
      Kind::App => "cargo:rustc-link-arg-bins",
      Kind::Dll => "cargo:rustc-link-arg-cdylib",
   };
   let path = if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
      let path = out.join("resources.res");
      fs::write(&path, res(&resources)).expect("writing resources.res");
      path
   } else {
      let arch = env::var("CARGO_CFG_TARGET_ARCH").expect("cargo sets CARGO_CFG_TARGET_ARCH");
      let path = out.join("resources.o");
      fs::write(&path, coff(&arch, &resources)).expect("writing resources.o");
      path
   };
   println!("{link}={}", path.display());
}

fn icons(ico: &[u8]) -> Vec<Resource> {
   const HEADER: usize = 6;
   const ENTRY: usize = 16;
   const SHARED: usize = 12;
   let u32_at = |at: usize| {
      let bytes = ico[at..at + 4].try_into().expect("four bytes");
      usize::try_from(u32::from_le_bytes(bytes)).expect("an icon under 4 GiB")
   };
   let count = u16::from_le_bytes([ico[4], ico[5]]);
   let mut group = ico[..HEADER].to_vec();
   let mut resources = Vec::new();
   for id in 1..=count {
      let entry = HEADER + usize::from(id - 1) * ENTRY;
      let (size, at) = (u32_at(entry + 8), u32_at(entry + SHARED));
      group.extend_from_slice(&ico[entry..entry + SHARED]);
      group.extend(id.to_le_bytes());
      resources.push(Resource::new(RT_ICON, id, ico[at..at + size].to_vec()));
   }
   resources.push(Resource::new(RT_GROUP_ICON, 1, group));
   resources
}

fn res(resources: &[Resource]) -> Vec<u8> {
   let mut res: Vec<u8> = [0u32, 32, 0xFFFF, 0xFFFF]
      .iter()
      .flat_map(|word| word.to_le_bytes())
      .collect();
   res.resize(32, 0);
   for found in resources {
      resource(&mut res, found);
   }
   res
}

fn coff(arch: &str, resources: &[Resource]) -> Vec<u8> {
   const HEADER: usize = 20;
   const SECTION: usize = 40;
   const DIRECTORY: usize = 16;
   const ENTRY: usize = 8;
   const DATA_ENTRY: usize = 16;
   const SUBDIRECTORY: u32 = 0x8000_0000;
   const CHARACTERISTICS: u32 = 0x4000_0040;
   const STATIC: u8 = 3;
   let (machine, rva_relocation): (u16, u16) = match arch {
      "x86_64" => (0x8664, 3),
      "aarch64" => (0xAA64, 2),
      "x86" => (0x014C, 7),
      other => panic!("no COFF machine for {other}"),
   };

   let count = resources.len();
   let directory = |entries: usize| DIRECTORY + entries * ENTRY;
   let kinds = resources
      .chunk_by(|left, right| left.kind == right.kind)
      .collect::<Vec<_>>();
   let names_at = directory(kinds.len());
   let languages_at = names_at + kinds.iter().map(|kind| directory(kind.len())).sum::<usize>();
   let entries_at = languages_at + count * directory(1);
   let mut data_at = entries_at + count * DATA_ENTRY;
   let mut section = Vec::new();
   let header = |section: &mut Vec<u8>, entries: u16| {
      section.extend([0u8; 12]);
      section.extend(0u16.to_le_bytes());
      section.extend(entries.to_le_bytes());
   };
   let u32_at = |at: usize| u32::try_from(at).expect("a resource section under 4 GiB");
   let entries = |count: usize| u16::try_from(count).expect("a few resources");

   header(&mut section, entries(kinds.len()));
   let mut name_at = names_at;
   for kind in &kinds {
      section.extend(u32::from(kind[0].kind).to_le_bytes());
      section.extend((u32_at(name_at) | SUBDIRECTORY).to_le_bytes());
      name_at += directory(kind.len());
   }
   let mut language_at = languages_at;
   for kind in &kinds {
      header(&mut section, entries(kind.len()));
      for found in *kind {
         section.extend(u32::from(found.id).to_le_bytes());
         section.extend((u32_at(language_at) | SUBDIRECTORY).to_le_bytes());
         language_at += directory(1);
      }
   }
   for index in 0..count {
      header(&mut section, 1);
      section.extend(0x0409u32.to_le_bytes());
      section.extend(u32_at(entries_at + index * DATA_ENTRY).to_le_bytes());
   }
   let mut relocations = Vec::new();
   for Resource { data, .. } in resources {
      relocations.push(u32_at(section.len()));
      section.extend(u32_at(data_at).to_le_bytes());
      section.extend(u32_at(data.len()).to_le_bytes());
      section.extend([0u8; 8]);
      data_at = (data_at + data.len()).next_multiple_of(8);
   }
   for Resource { data, .. } in resources {
      section.extend_from_slice(data);
      section.resize(section.len().next_multiple_of(8), 0);
   }

   let raw_at = HEADER + SECTION;
   let relocations_at = raw_at + section.len();
   let symbols_at = relocations_at + relocations.len() * 10;
   let mut out = Vec::new();
   out.extend(machine.to_le_bytes());
   out.extend(1u16.to_le_bytes());
   out.extend(0u32.to_le_bytes());
   out.extend(u32_at(symbols_at).to_le_bytes());
   out.extend(1u32.to_le_bytes());
   out.extend(0u16.to_le_bytes());
   out.extend(0u16.to_le_bytes());

   out.extend(*b".rsrc\0\0\0");
   out.extend(0u32.to_le_bytes());
   out.extend(0u32.to_le_bytes());
   out.extend(u32_at(section.len()).to_le_bytes());
   out.extend(u32_at(raw_at).to_le_bytes());
   out.extend(u32_at(relocations_at).to_le_bytes());
   out.extend(0u32.to_le_bytes());
   out.extend(
      u16::try_from(relocations.len())
         .expect("a few relocations")
         .to_le_bytes(),
   );
   out.extend(0u16.to_le_bytes());
   out.extend(CHARACTERISTICS.to_le_bytes());

   out.extend(section);
   for at in relocations {
      out.extend(at.to_le_bytes());
      out.extend(0u32.to_le_bytes());
      out.extend(rva_relocation.to_le_bytes());
   }
   out.extend(*b".rsrc\0\0\0");
   out.extend(0u32.to_le_bytes());
   out.extend(1i16.to_le_bytes());
   out.extend(0u16.to_le_bytes());
   out.extend([STATIC, 0]);
   out.extend(4u32.to_le_bytes());
   out
}

fn pad(bytes: &mut Vec<u8>) {
   bytes.resize(bytes.len().next_multiple_of(4), 0);
}

fn resource(res: &mut Vec<u8>, Resource { kind, id, data }: &Resource) {
   let size = u32::try_from(data.len()).expect("a resource under 4 GiB");
   let header = [
      size,
      32,
      0xFFFF | u32::from(*kind) << 16,
      0xFFFF | u32::from(*id) << 16,
      0,
      0x0409_0030,
      0,
      0,
   ];
   res.extend(header.iter().flat_map(|word| word.to_le_bytes()));
   res.extend_from_slice(data);
   pad(res);
}

fn utf16(text: &str) -> Vec<u8> {
   text
      .encode_utf16()
      .chain([0])
      .flat_map(u16::to_le_bytes)
      .collect()
}

fn node(key: &str, value_len: usize, text: bool, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
   let value_len = u16::try_from(value_len).expect("a short value");
   let mut out: Vec<u8> = [0, value_len, u16::from(text)]
      .iter()
      .flat_map(|word| word.to_le_bytes())
      .collect();
   out.extend(utf16(key));
   pad(&mut out);
   out.extend_from_slice(value);
   for child in children {
      pad(&mut out);
      out.extend_from_slice(child);
   }
   let len = u16::try_from(out.len()).expect("a block under 64 KiB");
   out[..2].copy_from_slice(&len.to_le_bytes());
   out
}

fn version_info(kind: Kind, parts: [u16; 4], strings: &[(&str, &str)]) -> Vec<u8> {
   let high = u32::from(parts[0]) << 16 | u32::from(parts[1]);
   let low = u32::from(parts[2]) << 16 | u32::from(parts[3]);
   let file_type = match kind {
      Kind::App => 1,
      Kind::Dll => 2,
   };
   let fixed: Vec<u8> = [
      0xFEEF_04BD,
      0x0001_0000,
      high,
      low,
      high,
      low,
      0x3F,
      0,
      0x0004_0004,
      file_type,
      0,
      0,
      0,
   ]
   .iter()
   .flat_map(|word: &u32| word.to_le_bytes())
   .collect();
   let strings: Vec<_> = strings
      .iter()
      .map(|(key, value)| {
         let value = utf16(value);
         node(key, value.len() / 2, true, &value, &[])
      })
      .collect();
   let table = node("040904B0", 0, true, &[], &strings);
   let translation = node("Translation", 4, false, &[0x09, 0x04, 0xB0, 0x04], &[]);
   node("VS_VERSION_INFO", fixed.len(), false, &fixed, &[
      node("StringFileInfo", 0, true, &[], &[table]),
      node("VarFileInfo", 0, true, &[], &[translation]),
   ])
}
