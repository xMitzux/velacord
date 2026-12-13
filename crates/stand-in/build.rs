fn main() {
   let unix = std::env::var("CARGO_CFG_UNIX").is_ok();
   if unix && std::env::var("CARGO_CFG_TARGET_VENDOR").as_deref() != Ok("apple") {
      println!("cargo:rustc-cdylib-link-arg=-Wl,--build-id=sha1");
   }
}
