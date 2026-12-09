# Contributing

Bug reports, ideas and pull requests are welcome. This is a Windows-only fork, so the build and test steps below are for Windows; the core still compiles on other platforms for development.

## Before you start

- Rust 1.90 or later (`rustup`), with the `clippy` and `rustfmt` components.
- Node 22 and pnpm 10.
- The WebView2 runtime and the Visual Studio C++ build tools, for the Tauri app.

## Run the app

```powershell
cd apps/desktop
pnpm install
pnpm tauri dev
```

The window opens with the development server. Log in settings are in **Settings → General**.

## Build the installer

```powershell
cd apps/desktop
.\build-appd.ps1
```

It runs `pnpm install` and `pnpm tauri build --bundles nsis`. The installer is written to `src-tauri/target/release/bundle/nsis/`.

## Checks

Core:

```powershell
cd core
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

Desktop:

```powershell
cd apps/desktop
pnpm typecheck
pnpm test
pnpm build
cd src-tauri
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

`cargo test` in `src-tauri` regenerates `apps/desktop/src/bindings.ts` from the core's types. Commit it with the change; CI fails if it is stale.

The MCP integration tests in `core/localhost-cli/tests/` spawn `/bin/sh` and Unix process groups, so they run only on Unix. On Windows, run the core's unit tests and the desktop app's checks.

## Try a build without touching your data

```powershell
$env:LOCALHOST_STORAGE_ROOT = "C:\Users\me\AppData\Local\Temp\appd-dev"
```

The core, the CLI and the app then read Projects, logs and Run records from that folder.

## Pull requests

- Branch from `main`, one topic per branch.
- Say what changed and why, how you checked it, and what you left out.
- Keep the existing vocabulary (Project, Service, Run, Port, Dependency, Environment Profile, Secret, Suggestion, Listener, the six Service States); see [AGENTS.md](AGENTS.md).
- Commits are kept as written (merge commits, no squash): one line saying what the commit does.
- There are no end-to-end UI tests. Check UI changes by running the app in light and dark, and with a screen reader for anything interactive.

## Writing code

- Match the surrounding code: naming, idioms and comment density.
- Rust: `cargo fmt`, and `cargo clippy --all-targets -- -D warnings` clean.
- TypeScript: strict; `pnpm typecheck` and `pnpm test` clean. Never edit `src/bindings.ts` by hand.
- New core behaviour comes with tests, against real processes. Don't mock the process layer.
- User-facing text is short and plain, and says what to do next when something goes wrong. Errors are worded once, in the core.

## Where things live

| Path | What |
|---|---|
| `core/localhost-core/` | Projects, Runs, logs, environment, Listeners, detection, persistence |
| `core/localhost-cli/` | the `localhost` command and `localhost mcp` |
| `apps/desktop/` | React + TypeScript UI and the Tauri shell |
| `docs/configuration.md` | the Project file format |
| `.github/workflows/ci.yml` | the Windows CI job |

See [AGENTS.md](AGENTS.md) for how the core and the app fit together.
