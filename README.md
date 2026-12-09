# appd

appd is a Windows app that starts your local development services when you sign in, then stays in the tray. It remembers how each Project runs, so you open one window instead of a row of terminal tabs, and Start All brings the whole Project up in dependency order.

appd is a Windows-only fork of [localhost](https://github.com/marcellosso/localhost), MIT licensed. It keeps the shared Rust core (Projects, Services, Runs, logs, Ports, environment and Secrets) and the Tauri desktop app. Automatic updates and the desktop coding-agent integration are removed; this fork ships one thing, the NSIS installer for Windows, from GitHub Releases.

## What it does

- **Start at login**: Settings turns on launching appd at sign-in, optionally running Start All for every Project. Closing the window keeps appd and its Services running in the tray.
- **Projects and Services**: a Project is a folder; a Service is one long-running command in it (`pnpm dev`, `uv run fastapi dev`, `docker compose up postgres`, `cargo run`). appd runs the command in `cmd.exe` with the user's environment and stops the whole process tree on demand.
- **Start All and Dependencies**: start every Service in dependency order, wait for each Dependency to be Running or Exited, and stop everything in reverse.
- **Port readiness**: a Service with a Port counts as Running once the Port accepts connections. If the Port is taken, appd says who holds it and can start on the next free one for that Run.
- **Ports view**: every TCP listener on the machine, attributed to a Service, a Project folder, or an Unmanaged Listener.
- **Logs**: each Run keeps its output in memory and on disk. All services merges the Project's logs, each line prefixed with its Service Key.
- **Environment and Secrets**: variables on the Project, each Service and an Environment Profile. Any variable can be a Secret, stored in Windows Credential Manager.
- **Project files**: export a Project to YAML and import it back, with Secret values left out. See [docs/configuration.md](docs/configuration.md).
- **Machines**: Projects on another computer reached with `ssh` show below this computer's and can be started, stopped and opened from here.

appd is not a bootloader, a CI runner, a production process manager, a Docker Desktop replacement or a terminal emulator. It runs the commands you already use, on your own machine, and never restarts a Service on its own.

## Install

Download the latest installer from [GitHub Releases](https://github.com/jiangood/appd/releases/latest):

```text
appd_<version>_x64-setup.exe
```

Run it. It installs for the current user only, so no administrator rights are needed. Windows 10 or 11, x64.

The installer is not code-signed yet, so SmartScreen may say "Windows protected your PC". Click **More info**, check that the file name is what you downloaded, then **Run anyway**.

<p align="center"><img src=".github/assets/first-launch-windows-more-info.png" width="400" height="374" alt="SmartScreen's “Windows protected your PC” dialog, with the More info link"></p>
<p align="center"><img src=".github/assets/first-launch-windows-run-anyway.png" width="400" height="374" alt="The same dialog after More info: the app's file name, Publisher: Unknown publisher, and the Run anyway button"></p>

There is no auto-update and no other download channel: every version is a GitHub Release, and installing a newer one replaces the old version.

## Build from source

Needs Rust 1.90 or later, Node 22, pnpm 10, the WebView2 runtime and the Visual Studio C++ build tools.

```powershell
cd apps/desktop
.\build-appd.ps1
```

The installer is written to `apps/desktop/src-tauri/target/release/bundle/nsis/`. To run the app in development instead:

```powershell
cd apps/desktop
pnpm install
pnpm tauri dev
```

Tests and checks are in [CONTRIBUTING.md](CONTRIBUTING.md).

## Data

Configuration, logs and Run records live in `%APPDATA%\appd`, never in your Project folders. Set `LOCALHOST_STORAGE_ROOT` to use another folder, for example to try a build without touching your data.

Secret values live in Windows Credential Manager as generic credentials under `io.github.marcellosso.localhost.secret/<account>`.

The app's own settings live in `%APPDATA%\io.github.jiangood.appd\settings.json`.

## Known gaps in this fork

- **WSL**: not supported. Projects run on Windows itself. A Project file exported from a WSL Project imports as a Windows Project once you choose its folder.
- **Coding agents**: the app no longer connects Claude Code, Cursor or Codex. The core still builds the `localhost mcp` server from `core/localhost-cli`, but it is not part of the installer.
- **Machines**: the app can show and control Projects on another computer over `ssh`, but that computer needs the `localhost` command from this repository (`cargo install --path core/localhost-cli`).
- **Updates**: no updater, no update notices, no update feeds.

## License

MIT, see [LICENSE](LICENSE). appd is a fork of localhost by Marcel Losso; the original copyright and licence are kept.
