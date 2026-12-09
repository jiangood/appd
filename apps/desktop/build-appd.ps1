$ErrorActionPreference = "Stop"

# rustup's shims may not be on a fresh shell's PATH yet.
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
  $cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
  if (Test-Path $cargoBin) { $env:Path = "$cargoBin;$env:Path" }
}

# Builds the Windows installer only: appd, no CLI sidecar, no updater artifacts.
# The result is src-tauri/target/release/bundle/nsis/appd_0.6.2_x64-setup.exe.

pnpm install
pnpm tauri build --bundles nsis --config tauri.appd.conf.json
