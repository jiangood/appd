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
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
New-Item -ItemType Directory -Force src-tauri/binaries | Out-Null
Copy-Item ../../core/target/release/appd.exe "src-tauri/binaries/appd-$target.exe" -Force
$said = (& "src-tauri/binaries/appd-$target.exe" --version).Trim()
if ($said -ne "appd $version") {
  throw "The appd command says '$said', not 'appd $version'"
}

pnpm install --frozen-lockfile
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
# pnpm runs the Tauri CLI through cmd.exe on Windows, which strips the
# quotes from an inline JSON config; a file keeps the override intact.
$bundleConfig = Join-Path $env:TEMP "appd-bundle-$PID.json"
[System.IO.File]::WriteAllText($bundleConfig, '{"bundle":{"externalBin":["binaries/appd"]}}', (New-Object System.Text.UTF8Encoding($false)))
try {
  pnpm tauri build --bundles nsis --config $bundleConfig
  $buildCode = $LASTEXITCODE
} finally {
  Remove-Item $bundleConfig -Force -ErrorAction SilentlyContinue
}
if ($buildCode -ne 0) { exit $buildCode }
