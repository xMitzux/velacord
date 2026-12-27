#[path = "../loader/winres.rs"] mod winres;

use std::env;

const COMMON_CONTROLS: &str = r#"type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*""#;
const WINDOWS_10_AND_11: &str = "{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}";

fn manifest() -> String {
   let run_as = r#"<requestedExecutionLevel level="asInvoker" uiAccess="false"/>"#;
   [
      r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
      r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">"#,
      r#"<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>"#,
      run_as,
      "</requestedPrivileges></security></trustInfo>",
      r#"<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>"#,
      &format!(r#"<supportedOS Id="{WINDOWS_10_AND_11}"/>"#),
      "</application></compatibility>",
      &format!(
         "<dependency><dependentAssembly><assemblyIdentity \
          {COMMON_CONTROLS}/></dependentAssembly></dependency>"
      ),
      "</assembly>\n",
   ]
   .join("\n")
}

fn main() {
   println!("cargo:rerun-if-changed=velacord.ico");
   let target = ["OS", "ENV"].map(|part| env::var(format!("CARGO_CFG_TARGET_{part}")).ok());
   if target.each_ref().map(Option::as_deref) == [Some("windows"), Some("gnu")] {
      println!("cargo:rustc-link-arg-bins=-Wl,--no-insert-timestamp");
   }
   winres::Details::program("velacord.exe", "Velacord launcher for Discord Phoenix")
      .manifest(&manifest())
      .icon(include_bytes!("velacord.ico"))
      .embed();
}
