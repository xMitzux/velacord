use std::{
   collections::BTreeMap,
   env,
   ffi::OsString,
   fs,
   num::NonZero,
   path::{
      Path,
      PathBuf,
   },
   process::Command,
   sync::{
      Mutex,
      PoisonError,
      mpsc,
   },
   thread,
};

use misstep::{
   OptionExt as _,
   Report,
   ResultExt as _,
};
use serde::{
   Deserialize,
   Serialize,
};
use wasmparser::{
   Parser,
   Payload,
};
use wit_component::ComponentEncoder;

const SECTION: &str = "velacord:manifest";
const TARGET: &str = "wasm32-unknown-unknown";
const FEATURES: [&str; 7] = [
   "bulk-memory",
   "bulk-memory-opt",
   "multivalue",
   "mutable-globals",
   "nontrapping-float-to-int",
   "reference-types",
   "sign-ext",
];

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
struct Manifest {
   #[serde(skip_serializing_if = "Option::is_none")]
   platform:    Option<Vec<String>>,
   version:     String,
   author:      String,
   description: String,
   #[serde(skip_serializing_if = "Option::is_none")]
   warning:     Option<String>,
   #[serde(skip_serializing_if = "Option::is_none")]
   risk:        Option<String>,
   #[serde(default, skip_serializing_if = "is_listed")]
   unlisted:    bool,
}

#[expect(
   clippy::trivially_copy_pass_by_ref,
   reason = "serde passes a reference"
)]
const fn is_listed(unlisted: &bool) -> bool {
   !*unlisted
}

#[derive(Serialize)]
pub struct Packed<'a> {
   name:     &'a str,
   manifest: Manifest,
}

pub struct Packer {
   names:     Vec<String>,
   workspace: PathBuf,
   target:    PathBuf,
   out:       PathBuf,
   dev:       bool,
}

fn run(command: &mut Command) -> misstep::Result<()> {
   let program = command.get_program().to_string_lossy().into_owned();
   let status = command
      .status()
      .with_context(|| format!("starting {program}"))?;
   if status.success() {
      Ok(())
   } else {
      Err(Report::msg(format!("{program} ended with {status}")))
   }
}

impl Packer {
   pub fn new(plugins: &[PathBuf], out: PathBuf, dev: bool) -> misstep::Result<Self> {
      let mut names: Vec<String> = Vec::new();
      let mut workspace: Option<PathBuf> = None;
      for plugin in plugins {
         let folder = fs::canonicalize(plugin).with_context(|| plugin.display().to_string())?;
         let (Some(parent), Some(name)) = (
            folder.parent(),
            folder.file_name().and_then(|name| name.to_str()),
         ) else {
            return Err(Report::msg(format!(
               "{} doesn't hold a plugin",
               folder.display()
            )));
         };
         if workspace
            .as_deref()
            .is_some_and(|workspace| workspace != parent)
         {
            return Err(Report::msg(format!(
               "{} is in another workspace than the plugins before it",
               folder.display()
            )));
         }
         workspace = Some(parent.to_owned());
         if names.iter().all(|known| known != name) {
            names.push(name.to_owned());
         }
      }
      let workspace = workspace.context("name at least one plugin folder")?;
      let mut target =
         env::var_os("CARGO_TARGET_DIR").map_or_else(|| workspace.join("target"), PathBuf::from);
      if dev {
         target.push("dev");
      }
      fs::create_dir_all(&out).with_context(|| out.display().to_string())?;
      Ok(Self {
         names,
         workspace,
         target,
         out,
         dev,
      })
   }

   pub fn build(&self) -> misstep::Result<()> {
      let mut cargo = Command::new("cargo");
      cargo
         .current_dir(&self.workspace)
         .env("CARGO_TARGET_DIR", &self.target)
         .env_remove("RUSTUP_TOOLCHAIN");
      if self.dev {
         cargo.env("CARGO_PROFILE_RELEASE_STRIP", "false");
         cargo.env(
            "CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS",
            "-Cpanic=abort --cfg velacord_dev",
         );
      }
      cargo.args(["build", "--release", "--target", TARGET]);
      for name in &self.names {
         cargo.args(["--package", name]);
      }
      run(&mut cargo)
   }

   pub fn wrap(&self) -> misstep::Result<Vec<Packed<'_>>> {
      let cores = thread::available_parallelism().map_or(1, NonZero::get);
      let queue = Mutex::new(self.names.iter().enumerate());
      let next = || queue.lock().unwrap_or_else(PoisonError::into_inner).next();
      let (finished, results) = mpsc::channel();
      thread::scope(|scope| {
         for _ in 0..cores.min(self.names.len()) {
            let finished = finished.clone();
            scope.spawn(move || {
               while let Some((at, name)) = next() {
                  let packed = self.wrap_one(name).with_context(|| name.clone());
                  finished.send((at, packed)).ok();
               }
            });
         }
      });
      drop(finished);
      let in_order: BTreeMap<usize, misstep::Result<Packed<'_>>> = results.into_iter().collect();
      in_order.into_values().collect()
   }

   fn wrap_one<'a>(&self, name: &'a str) -> misstep::Result<Packed<'a>> {
      let built = self
         .target
         .join(TARGET)
         .join("release")
         .join(name.replace('-', "_"))
         .with_extension("wasm");
      let small = self.target.join(format!("{name}.opt.wasm"));
      self.shrink(&built, &small)?;
      let module = fs::read(&small).with_context(|| small.display().to_string())?;
      let manifest = manifest(&module)?;
      let component = ComponentEncoder::default()
         .validate(true)
         .module(&module)
         .and_then(ComponentEncoder::encode)
         .map_err(|err| Report::msg(format!("making a component: {err:#}")))?;
      self::manifest(&component).context("the component lost its manifest")?;
      let packed = self.out.join(format!("{name}.wasm"));
      fs::write(&packed, component).with_context(|| packed.display().to_string())?;
      Ok(Packed { name, manifest })
   }

   fn shrink(&self, built: &Path, small: &Path) -> misstep::Result<()> {
      let mut tool =
         Command::new(env::var_os("WASM_OPT").unwrap_or_else(|| OsString::from("wasm-opt")));
      if self.dev {
         tool.arg("-g");
      }
      tool
         .arg("-Oz")
         .args(FEATURES.map(|feature| format!("--enable-{feature}")));
      run(tool.arg(built).arg("-o").arg(small))
   }
}

fn manifest(wasm: &[u8]) -> misstep::Result<Manifest> {
   for payload in Parser::new(0).parse_all(wasm) {
      if let Payload::CustomSection(section) = payload?
         && section.name() == SECTION
      {
         let manifest = serde_json::from_slice(section.data())
            .context("velacord_sdk::plugin! can't do without description, version and author")?;
         return Ok(manifest);
      }
   }
   Err(Report::msg("the plugin never calls velacord_sdk::plugin!"))
}
