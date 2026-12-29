use std::{
   borrow::Cow,
   collections::BTreeSet,
   hash::{
      DefaultHasher,
      Hash,
      Hasher,
   },
   panic::{
      AssertUnwindSafe,
      catch_unwind,
   },
   path::{
      Path,
      PathBuf,
   },
   sync::atomic::{
      AtomicBool,
      Ordering,
   },
   thread,
   time::Instant,
};

use sha2::Digest;
use wasmtime::{
   Config,
   Engine,
   component::{
      Component,
      HasSelf,
      InstancePre,
      Linker,
      types::ComponentItem,
   },
};

use super::{
   WasmError,
   exports::can_start,
   manifest::needs,
};
use crate::{
   permissions::Permission,
   wasm::{
      Guest,
      bindings,
   },
};

const MOST_COMPILERS: usize = 8;
const STACK: usize = 256 << 10;
const RESERVED_PER_MEMORY: u64 = 128 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Print {
   sha:            [u8; 32],
   pub(super) crc: u32,
}

impl Print {
   pub(super) fn of(bytes: &[u8]) -> Self {
      Self {
         sha: sha2::Sha256::digest(bytes).into(),
         crc: crc32fast::hash(bytes),
      }
   }

   pub(super) fn sha256(&self) -> String {
      crate::hex(&self.sha)
   }
}

pub(super) type Bytes<'bytes> = Result<Cow<'bytes, [u8]>, WasmError>;

pub(super) struct Compiler {
   pub(super) engine: Engine,
   linker:            Linker<Guest>,
   cache:             PathBuf,
}

pub(super) struct Wanted<'plugin> {
   pub(super) name:  &'plugin str,
   pub(super) print: Print,
   pub(super) size:  usize,
   pub(super) file:  Option<&'plugin Path>,
}

impl Compiler {
   pub(super) fn new(home: &Path) -> Result<Self, WasmError> {
      let mut config = Config::new();
      config.concurrency_support(true);
      config.wasm_component_model_async(true);
      config.epoch_interruption(true);
      config.max_wasm_stack(STACK);
      config.memory_reservation(RESERVED_PER_MEMORY);
      let engine = Engine::new(&config).map_err(|err| WasmError::start("engine", err))?;
      let mut linker = Linker::new(&engine);
      let linked =
         bindings::Everything::add_to_linker::<Guest, HasSelf<Guest>>(&mut linker, |guest| guest);
      linked.map_err(|err| WasmError::start("linker", err))?;
      let mut version = DefaultHasher::new();
      engine.precompile_compatibility_hash().hash(&mut version);
      let folder = format!("{:016x}", version.finish());
      Ok(Self {
         cache: home.join("cache").join("wasm").join(folder),
         engine,
         linker,
      })
   }

   pub(super) fn cached_at(&self, print: &Print) -> PathBuf {
      self.cache.join(print.sha256()).with_extension("cwasm")
   }

   fn cached(&self, name: &str, at: &Path) -> Option<Component> {
      let loaded = unsafe { Component::deserialize_file(&self.engine, at) };
      let loaded = loaded.inspect_err(|err| {
         if at.exists() {
            log::warn!("wasm: cached code for {name} did not load, compiling again: {err:#}");
         }
      });
      loaded.ok()
   }

   fn compile(&self, name: &str, bytes: &[u8], keep_at: &Path) -> Result<Component, WasmError> {
      let began = Instant::now();
      let compiled = Component::new(&self.engine, bytes).map_err(|err| {
         WasmError::Compile {
            name:    name.to_owned(),
            message: format!("{err:#}"),
         }
      })?;
      log::info!("wasm: compiled {name} in {:?}", began.elapsed());
      if let Ok(code) = compiled.serialize()
         && std::fs::create_dir_all(&self.cache).is_ok()
      {
         let kept = crate::atomic_file::replace(keep_at, &code);
         kept.unwrap_or_else(|err| log::warn!("wasm: could not cache {name}: {err}"));
      }
      Ok(compiled)
   }

   pub(super) fn compile_ahead<'bytes>(
      &self,
      mut wanted: Vec<Wanted<'_>>,
      read: impl Fn(&Wanted<'_>) -> Bytes<'bytes> + Sync,
   ) {
      let threads = threads(MOST_COMPILERS).min(wanted.len());
      if threads < 2 {
         return;
      }
      if let Err(err) = std::fs::create_dir_all(&self.cache) {
         let cache = self.cache.display();
         log::warn!("wasm: no code cache at {cache}, compiling plugins one at a time: {err}");
         return;
      }
      wanted.sort_by_key(|plugin| std::cmp::Reverse(plugin.size));
      let useless = AtomicBool::new(false);
      crate::parallel::map(&wanted, threads, |plugin| {
         let at = self.cached_at(&plugin.print);
         if useless.load(Ordering::Relaxed) || at.exists() {
            return;
         }
         let compiled = catch_unwind(AssertUnwindSafe(|| {
            let bytes = read(plugin)?;
            self.compile(plugin.name, &bytes, &at)
         }));
         if let Ok(Ok(_)) = compiled
            && !at.exists()
         {
            useless.store(true, Ordering::Relaxed);
         }
      });
   }

   pub(super) fn link<'bytes>(
      &self,
      name: &str,
      print: &Print,
      bytes: impl FnOnce() -> Bytes<'bytes>,
   ) -> Result<(InstancePre<Guest>, BTreeSet<Permission>), WasmError> {
      let at = self.cached_at(print);
      let component = match self.cached(name, &at) {
         Some(component) => component,
         None => {
            let compiled = self.compile(name, &bytes()?, &at)?;
            self.cached(name, &at).unwrap_or(compiled)
         },
      };
      let grants = self.grants(name, &component)?;
      let code = self.linker.instantiate_pre(&component).map_err(|err| {
         WasmError::TooNew {
            name:   name.to_owned(),
            detail: err.to_string(),
         }
      })?;
      can_start(&code).map_err(|err| WasmError::start(name, format!("{err:#}")))?;
      Ok((code, grants))
   }

   fn grants(&self, name: &str, component: &Component) -> Result<BTreeSet<Permission>, WasmError> {
      let kind = component.component_type();
      let interfaces = kind.imports(&self.engine).filter_map(|(import, item)| {
         matches!(item.ty, ComponentItem::ComponentInstance(_)).then_some(import)
      });
      let needed = interfaces.filter_map(|import| {
         let needed = needs(import).ok_or_else(|| {
            WasmError::UnknownImport {
               name:   name.to_owned(),
               import: import.to_owned(),
            }
         });
         needed.transpose()
      });
      needed.collect()
   }

   pub(super) fn sweep(&self, used: BTreeSet<PathBuf>) {
      let cache = self.cache.clone();
      let sweeper = thread::Builder::new().name("velacord-wasm-sweep".to_owned());
      let started = sweeper.spawn(move || {
         let removed = sweep(&cache, &used);
         if removed > 0 {
            log::info!("wasm: removed {removed} outdated compiled plugins");
         }
      });
      if let Err(err) = started {
         log::warn!("wasm: could not clean the code cache: {err}");
      }
   }
}

pub(super) fn threads(most: usize) -> usize {
   thread::available_parallelism()
      .map_or(1, usize::from)
      .min(most)
}

fn inside(folder: &Path) -> impl Iterator<Item = PathBuf> {
   std::fs::read_dir(folder)
      .into_iter()
      .flatten()
      .flatten()
      .map(|entry| entry.path())
}

fn sweep(cache: &Path, used: &BTreeSet<PathBuf>) -> usize {
   let versions = cache.parent().map(inside).into_iter().flatten();
   let old_versions = versions.filter(|path| path != cache && path.is_dir());
   let removed = old_versions
      .filter(|path| std::fs::remove_dir_all(path).is_ok())
      .count();
   let unused = inside(cache).filter(|path| {
      let compiled = path.extension().is_some_and(|kind| kind == "cwasm");
      compiled && !used.contains(path)
   });
   removed
      + unused
         .filter(|path| std::fs::remove_file(path).is_ok())
         .count()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn sweeping_keeps_what_is_used_and_what_is_not_ours() {
      let root = std::env::temp_dir().join(format!("velacord-sweep-{}", std::process::id()));
      let (cache, old) = (root.join("now"), root.join("before"));
      for folder in [&cache, &old] {
         std::fs::create_dir_all(folder).unwrap();
         for file in ["used.cwasm", "unused.cwasm", "notes.txt"] {
            std::fs::write(folder.join(file), "x").unwrap();
         }
      }
      std::fs::write(root.join("file"), "x").unwrap();
      let removed = sweep(&cache, &BTreeSet::from([cache.join("used.cwasm")]));
      assert_eq!(removed, 2);
      let left = inside(&cache).collect::<BTreeSet<_>>();
      assert_eq!(
         left,
         BTreeSet::from([cache.join("notes.txt"), cache.join("used.cwasm")])
      );
      assert!(!old.exists() && root.join("file").exists());
      std::fs::remove_dir_all(&root).unwrap();
   }
}
