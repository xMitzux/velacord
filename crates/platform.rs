use std::env;

fn cargo_says(name: &str) -> String {
   env::var(name).unwrap_or_else(|error| panic!("cargo sets {name}: {error}"))
}

pub fn aliases() {
   println!("cargo:rerun-if-changed=build.rs");
   println!("cargo:rerun-if-changed=../platform.rs");

   let system = cargo_says("CARGO_CFG_TARGET_OS");
   let intel = cargo_says("CARGO_CFG_TARGET_ARCH") == "x86_64";
   let arm = cargo_says("CARGO_CFG_TARGET_ARCH") == "aarch64";
   let desktop = ["windows", "linux", "macos"].contains(&system.as_str());

   alias("x86_desktop", intel && desktop);
   alias("arm64_desktop", arm && desktop);
   alias("inline_hooks", (intel || arm) && desktop);
   alias("desktop_locators", intel || arm && desktop || system == "macos");
}

fn alias(name: &str, applies: bool) {
   println!("cargo:rustc-check-cfg=cfg({name})");
   if applies {
      println!("cargo:rustc-cfg={name}");
   }
}
