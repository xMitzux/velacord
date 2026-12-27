<#
.SYNOPSIS
Build, hot-reload and live debug CLI for Velacord on Windows.

.EXAMPLE
.\scripts\dev.ps1                     # Build, copy plugins, restart Discord through the injector
.\scripts\dev.ps1 -Release            # The same with the release profile
.\scripts\dev.ps1 -SkipBuild          # Only rebundle and copy plugins, then restart
.\scripts\dev.ps1 -HotReload taptap   # Bundle and reload one plugin in the running Discord
.\scripts\dev.ps1 -Logs               # Print live logs from 127.0.0.1:4242
.\scripts\dev.ps1 -Ops banner         # Recent decoded UI-op batches matching "banner"
.\scripts\dev.ps1 -Events MESSAGE     # Gateway events, Discord's API requests and native hook hits
.\scripts\dev.ps1 -Tree               # Dump the live view tree from root
.\scripts\dev.ps1 -Test               # Run the desktop UI and theme unit tests
.\scripts\dev.ps1 -Sigscan strings "some text"   # Offline Discord.exe lookups: check, strings, refs, dis
#>
[CmdletBinding()]
param(
   [switch]$Release,
   [switch]$SkipBuild,
   [switch]$NoLaunch,
   [switch]$Test,
   [switch]$NoRuntime,
   [string]$HotReload,
   [switch]$Logs,
   [switch]$Health,
   [switch]$ResetOnboarding,
   [switch]$Ops,
   [switch]$Events,
   [switch]$Tree,
   [switch]$Clear,
   [switch]$Sigscan,
   [int]$Change,
   [Parameter(Position = 0)]
   [string]$Arg,
   [Parameter(Position = 1, ValueFromRemainingArguments = $true)]
   [string[]]$Rest
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "E:\phoenix-build\target" }

function Get-DebugHeaders {
   # The loader writes the token under the running install's data folder:
   # DiscordPhoenix for the official install, <channel>\phoenix for a Discord
   # channel install. Take the most recently written, which is the live one.
   $roots = @("DiscordPhoenix\velacord")
   foreach ($ch in 'Discord', 'DiscordCanary', 'DiscordPTB', 'DiscordDevelopment') {
      $roots += "$ch\phoenix\velacord"
   }
   $tokenFile = $roots |
      ForEach-Object { Join-Path $env:LOCALAPPDATA "$_\debug-shell-token" } |
      Where-Object { Test-Path $_ } |
      Sort-Object { (Get-Item $_).LastWriteTime } -Descending |
      Select-Object -First 1
   if (-not $tokenFile) { return @{} }
   @{ "X-Velacord-Token" = (Get-Content $tokenFile -Raw).Trim() }
}

function Invoke-DebugGet([string]$Path) {
   Invoke-RestMethod -Uri "http://127.0.0.1:4242$Path" -Headers (Get-DebugHeaders)
}

function Invoke-DebugPost([string]$Path, [string]$Body = "", [string]$ContentType = "text/plain") {
   Invoke-RestMethod -Uri "http://127.0.0.1:4242$Path" -Method Post -Body $Body -ContentType $ContentType -Headers (Get-DebugHeaders)
}

# Fast host unit tests
if ($Test) {
   Push-Location $RepoRoot
   try {
      $env:CARGO_TARGET_DIR = $TargetDir
      cargo +stable-x86_64-pc-windows-gnu test -p phoenix-ui-desktop -p phoenix-themes
      exit $LASTEXITCODE
   } finally {
      Pop-Location
   }
}

# Remote debug shell commands
if ($Clear) {
   Invoke-DebugPost "/clear" | ConvertTo-Json -Depth 4
   exit 0
}
if ($Logs) {
   Invoke-DebugGet "/logs"
   exit 0
}
if ($Health) {
   Invoke-DebugGet "/health" | ConvertTo-Json -Depth 6
   exit 0
}
if ($ResetOnboarding) {
   $conf = Join-Path $env:LOCALAPPDATA "DiscordPhoenix\velacord\launcher.conf"
   Remove-Item $conf -ErrorAction SilentlyContinue
   Write-Host "Removed $conf"
}
if ($Sigscan) {
   $tools = Join-Path (Split-Path $TargetDir -Parent) "wintools"
   if (Test-Path $tools) { $env:PATH = "$tools;$env:PATH" }
   $env:CARGO_TARGET_DIR = $TargetDir
   & cargo +stable-x86_64-pc-windows-gnu build -q --release -p sigscan
   if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   # Package 2.0.2 renamed the executable and Canary packages name it DiscordCanary;
   # the newest one wins when several are there.
   # FileVersionRaw has 16-bit parts (2.0.100825 reads 2.0.35289.0), so the
   # FileVersion string decides when it parses.
   $exe = Get-Item (Join-Path $env:LOCALAPPDATA "DiscordPhoenix\app\*") -Include Discord.exe, DiscordDevelopment.exe, DiscordCanary.exe |
      Sort-Object {
         $parsed = $null
         $text = "$($_.VersionInfo.FileVersion)".Trim() -split '\s+' | Select-Object -First 1
         if ([version]::TryParse($text, [ref]$parsed)) { $parsed } else { $_.VersionInfo.FileVersionRaw }
      }, Name | Select-Object -Last 1 -ExpandProperty FullName
   $sigscanArgs = @($exe)
   if ($Arg) { $sigscanArgs += $Arg }
   if ($Rest) { $sigscanArgs += $Rest }
   & (Join-Path $TargetDir "release\sigscan.exe") @sigscanArgs
   exit $LASTEXITCODE
}
if ($Ops) {
   $q = if ($Arg) { "?match=$([uri]::EscapeDataString($Arg))" } else { "" }
   Invoke-DebugGet "/ops$q" | ConvertTo-Json -Depth 12
   exit 0
}
if ($Events) {
   $q = if ($Arg) { "?match=$([uri]::EscapeDataString($Arg))" } else { "" }
   Invoke-DebugGet "/events$q" | ConvertTo-Json -Depth 12
   exit 0
}
if ($Tree) {
   $p = if ($Arg) { "/tree/$Arg" } else { "/tree" }
   Invoke-DebugGet $p | ConvertTo-Json -Depth 16
   exit 0
}

# Sub-second plugin hot-reload via Remote Debug Shell
if ($HotReload) {
   $entry = Join-Path $RepoRoot "plugins\$HotReload\Cargo.toml"
   if (-not (Test-Path $entry)) { throw "Plugin not found: $entry" }
   $tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) "phoenix-hot"
   $tmp = Join-Path $tmpDir "$HotReload.wasm"
   try {
      & node (Join-Path $RepoRoot "web\tools\bundle-plugins.ts") --out $tmpDir $HotReload
      if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
      $body = [System.IO.File]::ReadAllBytes($tmp)
      $resp = Invoke-RestMethod -Uri "http://127.0.0.1:4242/plugins/$HotReload" -Method Put -Body $body -ContentType "application/wasm" -Headers (Get-DebugHeaders)
      Write-Host "Hot-reloaded $HotReload`: $($resp | ConvertTo-Json -Compress)"
   } finally {
      Remove-Item $tmp -Force -ErrorAction SilentlyContinue
   }
   exit 0
}

# A change's loader and injector from circus's windows-build check, run with
# the installed plugins. Only the current patch set counts, so an upload after
# review can't swap in a binary nobody read.
if ($Change) {
   $review = "https://review.velacord.dev/changes/velacord%2Fvelacord~$Change"
   # Gerrit prefixes its JSON with )]}' against script inclusion.
   $info = (Invoke-WebRequest "$review`?o=CURRENT_REVISION" -UseBasicParsing).Content.Substring(4) | ConvertFrom-Json
   $sha = $info.current_revision
   # One folder per patch set: its output never changes, and the running
   # Discord may hold an earlier download's DLL open.
   $outDir = Join-Path $TargetDir "change\$sha"
   if (-not (Test-Path (Join-Path $outDir "phoenix.dll"))) {
      New-Item -ItemType Directory -Force $outDir | Out-Null
      foreach ($file in "lib/phoenix.dll", "bin/phoenix-inject.exe") {
         $url = "$review/revisions/$sha/circus-checks~ci-artifact?check=windows-build&path=$file"
         try {
            Invoke-WebRequest $url -OutFile (Join-Path $outDir (Split-Path $file -Leaf)) -UseBasicParsing
         } catch {
            Remove-Item $outDir -Recurse -Force
            throw "no $file from windows-build on change $Change (has it passed?): $($_.Exception.Message)"
         }
      }
   }
   Write-Host "Change $Change at $($sha.Substring(0, 8))"
   Get-Process Discord, DiscordDevelopment, DiscordCanary -ErrorAction SilentlyContinue |
      Where-Object { $_.Path -like "*DiscordPhoenix*" } |
      Stop-Process -Force
   Start-Sleep -Milliseconds 500
   $env:VELACORD_DEVTOOLS = "1"
   & (Join-Path $outDir "phoenix-inject.exe") (Join-Path $outDir "phoenix.dll")
   exit $LASTEXITCODE
}

# Desktop Phoenix: build the loader and injector, copy plugins to its home and
# restart Discord through the injector.
Push-Location $RepoRoot
try {
   $profileName = if ($Release) { "release" } else { "dev-fast" }
   if (-not $SkipBuild) {
      # Git's MinGW dlltool writes raw-dylib import libraries its ld cannot
      # link, so take dlltool from the toolchain, with the `as` it runs from
      # its own directory, and keep Git's gcc for SQLite.
      $tools = Join-Path (Split-Path $TargetDir -Parent) "wintools"
      if (-not (Test-Path (Join-Path $tools "as.exe"))) {
         New-Item -ItemType Directory -Force $tools | Out-Null
         $sysroot = rustup run stable-x86_64-pc-windows-gnu rustc --print sysroot
         Copy-Item (Join-Path $sysroot "lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained\dlltool.exe") $tools -Force
         Copy-Item (Get-Command as.exe).Source $tools -Force
      }
      $env:PATH = "$tools;$env:PATH"
      if (-not (Get-Command gcc.exe -ErrorAction SilentlyContinue) -and (Test-Path "C:\Program Files\Git\mingw64\bin\gcc.exe")) {
         # Newer Git for Windows keeps gcc's libiconv and libwinpthread only
         # beside cc1, so gcc.exe fails to start (0xc0000135) without it.
         $env:PATH = "$env:PATH;C:\Program Files\Git\mingw64\bin"
         Get-ChildItem "C:\Program Files\Git\mingw64\libexec\gcc\x86_64-w64-mingw32" -Directory -ErrorAction SilentlyContinue |
            ForEach-Object { $env:PATH = "$env:PATH;$($_.FullName)" }
      }
      # wasm-opt for the plugin bundler.
      $buildBin = Join-Path (Split-Path $TargetDir -Parent) "bin"
      if (Test-Path $buildBin) { $env:PATH = "$buildBin;$env:PATH" }
      $env:CARGO_TARGET_DIR = $TargetDir
      # A running Phoenix maps the DLL, so cargo can't replace it, but Windows
      # lets a mapped file be renamed.
      $dll = Join-Path $TargetDir "$profileName\phoenix.dll"
      if (Test-Path $dll) {
         Remove-Item "$dll.old" -Force -ErrorAction SilentlyContinue
         Move-Item $dll "$dll.old" -Force -ErrorAction SilentlyContinue
      }
      Write-Host "Building phoenix-loader and phoenix-inject (windows, profile=$profileName)..."
      $cargoArgs = @("+stable-x86_64-pc-windows-gnu", "build", "-p", "phoenix-loader", "-p", "phoenix-inject")
      if ($Release) { $cargoArgs += "--release" } else { $cargoArgs += @("--profile", "dev-fast") }
      & cargo @cargoArgs
      if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   }

   node web/tools/bundle-plugins.ts
   if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   $pluginDir = Join-Path $env:LOCALAPPDATA "DiscordPhoenix\velacord\plugins"
   New-Item -ItemType Directory -Force $pluginDir | Out-Null
   (Get-Content (Join-Path $RepoRoot "web\plugins\index.json") -Raw | ConvertFrom-Json) |
      Where-Object { $_.name -ne "example" } |
      ForEach-Object { Copy-Item (Join-Path $RepoRoot "web\plugins\$($_.name).wasm") $pluginDir -Force }

   if (-not $NoLaunch) {
      Get-Process Discord, DiscordDevelopment, DiscordCanary -ErrorAction SilentlyContinue |
         Where-Object { $_.Path -like "*DiscordPhoenix*" } |
         Stop-Process -Force
      Start-Sleep -Milliseconds 500
      $outDir = Join-Path $TargetDir $profileName
      $injectArgs = @()
      if ($NoRuntime) { $injectArgs += "--no-runtime" }
      # The debug shell otherwise waits for DevTools to open; -Logs and friends need it.
      $env:VELACORD_DEVTOOLS = "1"
      $injectArgs += (Join-Path $outDir "phoenix.dll")
      & (Join-Path $outDir "phoenix-inject.exe") @injectArgs
      exit $LASTEXITCODE
   }
} finally {
   Pop-Location
}
