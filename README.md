# appd

appd is a desktop and command-line app for Windows and Linux that starts your local development apps when you sign in, then stays in the tray. It remembers how each App runs, so you open one window instead of a row of terminal tabs, and Start All brings everything you need up in dependency order.

appd is a fork of [localhost](https://github.com/marcellosso/localhost), MIT licensed. It keeps the shared Rust core (Apps, Runs, logs, Ports and environment), the Tauri desktop app for Windows and Linux, and the `appd` command. Automatic updates and the desktop coding-agent integration are removed.

## What it does

- **Start at login**: Settings turns on launching appd at sign-in, optionally running Start All. Closing the window keeps appd and its Apps running in the tray.
- **Apps**: one App is one long-running command with its key, working directory, environment and optional Port (`pnpm dev`, `uv run fastapi dev --port $PORT`, `cargo run`). appd runs the command in your login shell (`$SHELL -l -c`; `cmd.exe` on Windows) and stops the whole process tree on demand.
- **Start All and Dependencies**: start every App in dependency order, wait for each Dependency to be Running or Exited, and stop everything in reverse.
- **Port readiness**: an App with a Port counts as Running once the Port accepts connections. If the Port is taken, appd says who holds it.
- **Ports view**: every TCP listener on the machine, attributed to a Run or shown as an Unmanaged Listener.
- **Logs**: each Run keeps its output in memory and on disk. All apps merges every App's logs, each line prefixed with its App Key.
- **Environment**: per-App variables, stored as plain name/value maps in `config.json`.
- **Configuration**: one `config.json` in appd's storage holds every App with its environment and the app's settings. Export Configuration writes the whole file; Import Configuration validates and replaces it. See [docs/configuration.md](docs/configuration.md).
- **Command line**: control the same Apps and storage as the app: `ls`, `logs`, `start`, `stop`, `restart`, `add`, `edit`, `remove`, `info`, `serve` and `service`. `appd info` shows the version, storage root and the path of `config.json`. `appd serve` exposes LAN access on a headless host, and `appd service install` runs it as a systemd service at boot.

appd is not a bootloader, a CI runner, a production process manager or a terminal emulator. It runs the commands you already use, on your own machine, and never restarts an App on its own.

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
appd ls [app] [--json] [--stats] [--watch]   # every App and its state; --stats adds CPU/memory
appd logs <app> [--follow|-f] [--lines|-n N] [--clear]
appd start [app…]                 # start in the background
appd stop [app…]                  # stop Apps
appd restart [app…]               # stop and start again
appd add <key> --working-directory <dir> --command <line> [--port N] [--depends-on KEY…]
         [--manual] [--run-before LINE] [--restart-time HH:MM]
appd edit <key> [--key NEW] [--working-directory DIR] [--command LINE]
         [--port N|--no-port] [--depends-on KEY…|--no-dependencies]
         [--manual|--no-manual] [--run-before LINE|--no-run-before]
         [--restart-time HH:MM|--no-restart-time]
appd remove <key>                 # stop it, then remove it and its logs
appd info                         # version, storage root and config.json path
appd serve [--bind ADDR] [--port N] --password-file <file>
appd service install|uninstall|status [--user] [--password-file <file> ...]
```

With no App names, `start` acts on every App that is not Manual, while `stop` and `restart` act on every App. Apps are matched by their keys, or by letters in order: `appd start ap` finds `api`, `appd start wb` finds `web`. `ls`, `logs`, `add`, `edit`, `remove` and `start`/`stop`/`restart` drive the same shared core as the desktop app; with no shared core running, Apps show as Stopped. There are no CLI import/export commands: `appd info` shows the one `config.json` to copy or back up. See [core/README.md](core/README.md#the-appd-command) for more.

### Headless Linux hosts

`appd serve` runs the shared core and the LAN server without the desktop app, so existing desktop clients can connect to a headless machine:

```sh
appd serve --bind 0.0.0.0 --port 47820 --password-file /etc/appd/lan-password
```

`appd service install` writes a systemd unit that runs `appd serve` at boot and keeps it running in the background. Without `--user` it installs a system service under `/etc/systemd/system/appd.service` (run with sudo); with `--user` it writes `~/.config/systemd/user/appd.service` and enables lingering so the service starts at boot without signing in. `service uninstall` removes it, and `service status` shows whether it is installed, active and enabled. The unit keeps the storage root (`APPD_STORAGE_ROOT`), bind address, port and password file given at install time. The password file is kept as plain text and LAN traffic is plain TCP, so only use it on a trusted local network.

## LAN access

One appd can drive another appd on the same local network:

1. On the host, open **Settings › Remote**, set an access password, and turn on **Allow LAN access**. The address shown is the one the other computer connects to, e.g. `192.168.1.20:47820`.
2. On the other computer, open **Settings › Remote** (or the server picker in the sidebar) and choose **Add Server…**. Enter that address and the password.
3. The app then shows the host's Apps and Ports, and edits and start/stop actions happen there.
4. While connected, **Files** in the sidebar browses the host's folders: upload files or folders (including a `.zip` archive such as a build's `dist\cvs-server.zip`), create and delete folders or files, and choose **Extract Here** on a `.zip` to extract it into the folder that holds it. Stop Apps that use the files before replacing them; extracting replaces same-named files and leaves other files in place.

The server address and password are kept in the `settings` block of the connecting computer's `config.json`. Passwords are stored in plain text, like environment values in the configuration, and LAN traffic is plain TCP without encryption for now, so only use this on a trusted local network. Windows may ask to let appd through the firewall the first time; allow **Private networks**.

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

Configuration, logs and Run records live in appd's own storage, never in your project folders:

- Windows: `%APPDATA%\appd`
- Linux: `$XDG_DATA_HOME/appd` (by default `~/.local/share/appd`)

Set `APPD_STORAGE_ROOT` to use another folder, for example to try a build without touching your data.

The storage root holds one `config.json` with every App and its environment, and the desktop app's settings. Every environment value is **written in plain text**, including keys and passwords, so anyone who can read your files can read them. Earlier versions kept one `projects/<PROJECT-ID>.json` per Project or a schema-2 or schema-3 `config.json` with Environment Profiles, Secrets and a shared environment; this version refuses those files and leaves them untouched. The desktop app still migrates its earlier `settings.json` into `config.json` when needed.

## Platform notes

- **Linux tray**: the tray icon uses AppIndicator. Stock GNOME needs the AppIndicator and KStatusNotifierItem Support extension; without a tray, closing the window still leaves Apps running and launching appd again opens it.
- **Linux AppImage**: AppImage builds rely on the system's WebKitGTK and tray libraries, as listed under Build from source.
- **Plain-text values**: every environment value is stored in `config.json` in plain text on every platform in this fork; see [Data](#data).

## Known gaps in this fork

- **WSL**: not supported. Apps run on Windows itself.
- **Coding agents**: the app doesn't connect Claude Code, Cursor or Codex, and the core no longer serves an `mcp` command.
- **Updates**: no updater, no update notices, no update feeds.
- **macOS**: not built or supported.

## License

MIT, see [LICENSE](LICENSE). appd is a fork of localhost by Marcel Losso; the original copyright and licence are kept.
