pub mod detect;

#[cfg(target_arch = "wasm32")]
include!("plugin.rs");
