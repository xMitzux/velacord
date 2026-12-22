#[path = "../loader/winres.rs"] mod winres;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;

const ICON: &[u8] = include_bytes!("velacord.ico");

fn main() {
   println!("cargo:rerun-if-changed=velacord.ico");
   let target = |name: &str| std::env::var(format!("CARGO_CFG_TARGET_{name}"));
   if target("OS").as_deref() == Ok("windows") && target("ENV").as_deref() == Ok("gnu") {
      println!("cargo:rustc-link-arg-bins=-Wl,--no-insert-timestamp");
   }
   winres::embed(
      winres::Kind::App,
      "velacord.exe",
      "Velacord launcher for Discord Phoenix",
      Some(MANIFEST),
      Some(ICON),
   );
}
