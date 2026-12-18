$ErrorActionPreference = "Stop"

# rustup's shims may not be on a fresh shell's PATH yet.
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
  $cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
  if (Test-Path $cargoBin) { $env:Path = "$cargoBin;$env:Path" }
}

# Builds the Windows installer with the appd command bundled beside appd-app.exe.
# The result is src-tauri/target/release/bundle/nsis/appd_<version>_x64-setup.exe.

$version = (Get-Content src-tauri/tauri.conf.json -Raw | ConvertFrom-Json).version
$target = ((rustc -vV | Select-String '^host: ').Line -replace '^host: ', '').Trim()

$env:APPD_VERSION = $version
cargo build --manifest-path ../../core/Cargo.toml -p cli --bin appd --release
New-Item -ItemType Directory -Force src-tauri/binaries | Out-Null
Copy-Item ../../core/target/release/appd.exe "src-tauri/binaries/appd-$target.exe" -Force
$said = (& "src-tauri/binaries/appd-$target.exe" --version).Trim()
if ($said -ne "appd $version") {
  throw "The appd command says '$said', not 'appd $version'"
}

pnpm install --frozen-lockfile
pnpm tauri build --bundles nsis --config '{"bundle":{"externalBin":["binaries/appd"]}}'
