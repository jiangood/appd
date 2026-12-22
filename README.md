# appd

appd is a desktop and command-line app for Windows and Linux that starts your local development services when you sign in, then stays in the tray. It remembers how each Project runs, so you open one window instead of a row of terminal tabs, and Start All brings the whole Project up in dependency order.

appd is a fork of [localhost](https://github.com/marcellosso/localhost), MIT licensed. It keeps the shared Rust core (Projects, Services, Runs, logs, Ports, environment and Secrets), the Tauri desktop app for Windows and Linux, and the `appd` command. Automatic updates and the desktop coding-agent integration are removed.

## What it does

- **Start at login**: Settings turns on launching appd at sign-in, optionally running Start All for every Project. Closing the window keeps appd and its Services running in the tray.
- **Projects and Services**: a Project is a named group of Services; a Service is one long-running command with its own working directory (`pnpm dev`, `uv run fastapi dev`, `docker compose up postgres`, `cargo run`). appd runs the command in your login shell (`$SHELL -l -c`; `cmd.exe` on Windows) and stops the whole process tree on demand.
- **Start All and Dependencies**: start every Service in dependency order, wait for each Dependency to be Running or Exited, and stop everything in reverse.
- **Port readiness**: a Service with a Port counts as Running once the Port accepts connections. If the Port is taken, appd says who holds it.
- **Ports view**: every TCP listener on the machine, attributed to a Service, a Project folder, or an Unmanaged Listener.
- **Logs**: each Run keeps its output in memory and on disk. All services merges the Project's logs, each line prefixed with its Service Key.
- **Environment and Secrets**: variables on the Project, each Service and an Environment Profile. Any variable can be a Secret: masked in the app, stored in the Project Configuration like the others.
- **Project files**: export a Project to YAML and import it back, Secrets and their values included. Field names follow Docker Compose where they can (`command`, `working_dir`, `ports`, `environment`, `depends_on`). See [docs/configuration.md](docs/configuration.md).
- **Command line**: Docker-like commands over the same Projects and storage as the app: `ps`, `status`, `stats`, `logs`, `start`, `stop`, `restart`, `up` and `down`. `up` runs Services in the foreground until Ctrl-C; `start` runs them in the background.

appd is not a bootloader, a CI runner, a production process manager, a Docker Desktop replacement or a terminal emulator. It runs the commands you already use, on your own machine, and never restarts a Service on its own.

## Install

Download the latest release from [GitHub Releases](https://github.com/jiangood/appd/releases/latest).

| | Download | Needs |
|---|---|---|
| **Windows** | `appd_<version>_x64-setup.exe` | Windows 10 or 11 x64. Installs for the current user only, no administrator rights. |
| **Ubuntu, Debian** | `appd-app_<version>_amd64.deb` | Ubuntu 22.04+, Debian 12+, x86_64 |
| **Fedora** | `appd-app-<version>-1.x86_64.rpm` | x86_64 |
| **Other Linux** | `appd-app_<version>_amd64.AppImage` | x86_64, glibc as new as Ubuntu 22.04's |

On Windows, run the installer: installing a newer version replaces the old one. The installer is not code-signed yet, so SmartScreen may say "Windows protected your PC": click **More info**, then **Run anyway**.

On Ubuntu/Debian run `sudo apt install ./appd-app_<version>_amd64.deb`; on Fedora run `sudo dnf install ./appd-app-<version>-1.x86_64.rpm`. For the AppImage, `chmod +x` it and run it.

The Linux packages install the app as `appd-app` and the `appd` command as `/usr/bin/appd`. On Windows the command is installed beside the app as `appd.exe`; add that folder to `PATH` to run `appd` from any terminal. To build the command from a checkout instead, run `cargo install --path core/cli`.

## The command line

The `appd` command uses the same core and the same data as the app:

```sh
appd projects                # every Project
appd ps [project] [-a]       # running Services, like docker ps
appd status my-saas          # which Services are running in a Project
appd stats [--no-stream] my-saas [web]   # CPU and memory, like docker stats
appd logs my-saas [web]      # the latest Run's output
appd start my-saas [web …]   # start in the background
appd stop my-saas [web …]    # stop running Services
appd restart my-saas [web …] # stop and start again
appd up my-saas [web …]      # run in the foreground; Ctrl-C stops everything
appd down [my-saas]          # stop a Project, or every Project
```

Projects and Services are matched by their names, or by letters of either in order: `appd up ashop web` finds Project `acme-shop` and its Service `web`. See [core/README.md](core/README.md#the-appd-command) for more.

## LAN access

One appd can drive another appd on the same local network:

1. On the host, open **Settings › Remote**, set an access password, and turn on **Allow LAN access**. The address shown is the one the other computer connects to, e.g. `192.168.1.20:47820`.
2. On the other computer, open **Settings › Remote** (or the server picker above the Projects) and choose **Add Server…**. Enter that address and the password.
3. The app then shows the host's Projects and Services, and edits and start/stop actions happen there.
4. While connected, **Files** in the sidebar browses the host's folders: upload files or folders (including a `.zip` archive such as a build's `dist\cvs-server.zip`), create and delete folders or files, and choose **Extract Here** on a `.zip` to extract it into the folder that holds it. Stop Services that use the files before replacing them; extracting replaces same-named files and leaves other files in place.

The server address and password are kept in the connecting computer's `settings.json`. Passwords are stored in plain text, like Secrets in a Project Configuration, and LAN traffic is plain TCP without encryption for now, so only use this on a trusted local network. Windows may ask to let appd through the firewall the first time; allow **Private networks**.

## Build from source

Needs Rust 1.90 or later, Node 22 and pnpm 10.

On Linux, install the WebKitGTK and tray libraries, then build the `.deb`, `.rpm` and AppImage:

```sh
sudo apt-get install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev \
  librsvg2-dev libxdo-dev libssl-dev libarchive-tools
cd apps/desktop
./build-appd.sh
```

The packages are written to `apps/desktop/src-tauri/target/release/bundle/`. The script builds the `appd` command too and bundles it into every package, then checks that each package carries it.

On Windows, install the WebView2 runtime and the Visual Studio C++ build tools, then build the NSIS installer (also with the `appd` command bundled):

```powershell
cd apps/desktop
.\build-appd.ps1
```

The installer is written to `apps/desktop/src-tauri/target/release/bundle/nsis/`. To run the app in development instead:

```sh
cd apps/desktop
pnpm install
pnpm tauri dev
```

Tests and checks are in [AGENTS.md](AGENTS.md).

## Data

Configuration, logs and Run records live in appd's own storage, never in your Project folders:

- Windows: `%APPDATA%\appd`
- Linux: `$XDG_DATA_HOME/appd` (by default `~/.local/share/appd`)

Set `APPD_STORAGE_ROOT` to use another folder, for example to try a build without touching your data.

Secret values are kept with the other variables in appd's storage and in an exported Project file. They are masked in the app but **written in plain text**, so anyone who can read your files can read them.

The app's own settings live in `%APPDATA%\io.github.jiangood.appd\settings.json` on Windows and `~/.config/io.github.jiangood.appd/settings.json` on Linux.

## Platform notes

- **Linux tray**: the tray icon uses AppIndicator. Stock GNOME needs the AppIndicator and KStatusNotifierItem Support extension; without a tray, closing the window still leaves Services running and launching appd again opens it.
- **Linux AppImage**: AppImage builds rely on the system's WebKitGTK and tray libraries, as listed under Build from source.
- **Secrets**: Secret values are stored in the Project Configuration in plain text on every platform in this fork; see [Data](#data).

## Known gaps in this fork

- **WSL**: not supported. Projects run on Windows itself.
- **Coding agents**: the app doesn't connect Claude Code, Cursor or Codex, and the core no longer serves an `mcp` command.
- **Updates**: no updater, no update notices, no update feeds.
- **macOS**: not built or supported.

## License

MIT, see [LICENSE](LICENSE). appd is a fork of localhost by Marcel Losso; the original copyright and licence are kept.
