use std::{
   env,
   path::PathBuf,
};

const EVERYWHERE: &[&str] = &[
   "shadowhook.c",
   "sh_enter.c",
   "sh_hub.c",
   "sh_island.c",
   "sh_recorder.c",
   "sh_safe.c",
   "sh_switch.c",
   "sh_task.c",
   "common/sh_errno.c",
   "common/sh_log.c",
   "common/sh_ref.c",
   "common/sh_trampo.c",
   "common/sh_util.c",
];
const X86: &[&str] = &[
   "arch/x86/sh_glue.S",
   "arch/x86/sh_inst.c",
   "arch/x86/sh_x86.c",
];
const ARM64: &[&str] = &[
   "arch/arm64/sh_a64.c",
   "arch/arm64/sh_glue.S",
   "arch/arm64/sh_inst.c",
];
const WINDOWS: &[&str] = &[
   "windows/sh_fixup.c",
   "windows/sh_linker.c",
   "windows/sh_pthread.c",
   "windows/sh_sig.c",
];
const MACOS: &[&str] = &[
   "common/bytesig.c",
   "darwin/sh_fixup.c",
   "darwin/sh_linker.c",
];
const LINUX: &[&str] = &[
   "sh_elf.c",
   "sh_linker.c",
   "sh_xdl.c",
   "common/bytesig.c",
   "common/sh_fixup.c",
   "third_party/xdl/xdl.c",
   "third_party/xdl/xdl_iterate.c",
   "third_party/xdl/xdl_linker.c",
   "third_party/xdl/xdl_lzma.c",
   "third_party/xdl/xdl_util.c",
];

fn main() {
   println!("cargo:rerun-if-changed=build.rs");
   println!("cargo:rerun-if-changed=c");
   let root =
      PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("cargo names the folder")).join("c");
   let target = |part: &str| env::var(format!("CARGO_CFG_TARGET_{part}")).unwrap_or_default();

   let (folder, for_processor) = match target("ARCH").as_str() {
      "x86_64" => ("arch/x86", X86),
      "aarch64" => ("arch/arm64", ARM64),
      other => panic!("no hooks for {other} processors"),
   };
   let mut build = cc::Build::new();
   build.std("c11").opt_level_str("s").warnings(false);
   for include in [
      ".",
      "include",
      folder,
      "common",
      "third_party/xdl",
      "third_party/bsd",
      "third_party/lss",
   ] {
      build.include(root.join(include));
   }

   let for_system = match (target("OS").as_str(), target("ENV").as_str()) {
      ("windows", env) => {
         build.include(root.join("windows/include"));
         if env == "msvc" {
            build
               .compiler("clang-cl")
               .include(root.join("windows/msvc"));
            let out = env::var_os("OUT_DIR").expect("cargo names the output folder");
            env::set_current_dir(out).expect("the output folder exists");
         }
         WINDOWS
      },
      ("macos", _) => MACOS,
      ("linux", "gnu") => {
         build.compiler("clang").define("_GNU_SOURCE", None);
         LINUX
      },
      (system, env) => panic!("no hooks for {system} {env}"),
   };
   build
      .files(
         [EVERYWHERE, for_processor, for_system]
            .concat()
            .into_iter()
            .map(|file| root.join(file)),
      )
      .compile("shadowhook");
}
