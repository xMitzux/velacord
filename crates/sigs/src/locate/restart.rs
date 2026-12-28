use phoenix_hook::image::Image;

use crate::{
   Found,
   pick::Pick,
};

pub const WINDOWS_RESTART_SCRIPT: &str = r#"
            $pidToWaitFor = $env:ZED_RESTART_PID
            $exePath = $env:ZED_RESTART_EXECUTABLE
            $argumentList = $env:ZED_RESTART_ARGUMENTS

            [Environment]::SetEnvironmentVariable("ZED_RESTART_PID", $null)
            [Environment]::SetEnvironmentVariable("ZED_RESTART_EXECUTABLE", $null)
            [Environment]::SetEnvironmentVariable("ZED_RESTART_ARGUMENTS", $null)

            while ($true) {
                $process = Get-Process -Id $pidToWaitFor -ErrorAction SilentlyContinue
                if (-not $process) {
                    if ([string]::IsNullOrEmpty($argumentList)) {
                        Start-Process -FilePath $exePath
                    } else {
                        Start-Process -FilePath $exePath -ArgumentList $argumentList
                    }
                    break
                }
                Start-Sleep -Seconds 0.1
            }
            "#;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RestartVars {
   Zed,
   Gpui,
}

impl RestartVars {
   pub const SHIPPED: &str = "ZED_RESTART_";

   #[must_use]
   pub const fn prefix(self) -> &'static str {
      if matches!(self, Self::Gpui) {
         "GPUI_RESTART_"
      } else {
         Self::SHIPPED
      }
   }

   #[must_use]
   pub fn named(self, script: &str) -> String {
      script.replace(Self::SHIPPED, self.prefix())
   }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct RestartScript {
   pub at:   usize,
   pub len:  usize,
   pub vars: RestartVars,
}

pub fn windows_restart_script(image: &Image<'_>) -> Found<RestartScript> {
   let found = [RestartVars::Zed, RestartVars::Gpui]
      .into_iter()
      .flat_map(|vars| {
         let script = vars.named(WINDOWS_RESTART_SCRIPT);
         let places = image.find_data(script.as_bytes()).into_iter();
         places.map(move |at| {
            RestartScript {
               at,
               len: script.len(),
               vars,
            }
         })
      });
   found.single("Windows restart script")
}
