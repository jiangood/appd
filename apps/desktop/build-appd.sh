#!/bin/bash
# Builds the Linux packages: appd-app with the appd command bundled beside it.
# The result is src-tauri/target/release/bundle/{deb,rpm,appimage}/.
# Needs Rust 1.90+, Node 22, pnpm 10, and the WebKitGTK/AppIndicator packages
# listed in README.md.
set -euo pipefail

if ! command -v cargo >/dev/null 2>&1 && [ -d "$HOME/.cargo/bin" ]; then
    export PATH="$HOME/.cargo/bin:$PATH"
fi

cd "$(dirname "$0")"
version=$(node -p "require('./src-tauri/tauri.conf.json').version")
target=$(rustc -vV | sed -n 's/^host: //p')

echo "==> Building the appd command ($version)" >&2
APPD_VERSION=$version cargo build --manifest-path ../../core/Cargo.toml -p cli --bin appd --release
mkdir -p src-tauri/binaries
cp ../../core/target/release/appd "src-tauri/binaries/appd-$target"
chmod +x "src-tauri/binaries/appd-$target"
said=$("src-tauri/binaries/appd-$target" --version)
if [[ $said != "appd $version" ]]; then
    echo "error: the appd command says '$said', not 'appd $version'" >&2
    exit 1
fi

echo "==> Building appd $version (.deb, .rpm, AppImage)" >&2
pnpm install --frozen-lockfile
pnpm tauri build --bundles deb,rpm,appimage \
    --config '{"bundle":{"externalBin":["binaries/appd"]}}'

if command -v dpkg-deb >/dev/null && command -v bsdtar >/dev/null; then
    ../../scripts/check-linux-packages.sh src-tauri/target/release/bundle "$version"
fi
