# appd

appd is a desktop and command-line app for Windows and Linux that starts your local development apps when you sign in, then stays in the tray. It remembers how each App runs, so you open one window instead of a row of terminal tabs, and Start All brings everything you need up in dependency order.

appd is a fork of [localhost](https://github.com/marcellosso/localhost), MIT licensed. It keeps the shared Rust core (Apps, Runs, logs, Ports, environment and Secrets), the Tauri desktop app for Windows and Linux, and the `appd` command. Automatic updates and the desktop coding-agent integration are removed.

## What it does

- **Start at login**: Settings turns on launching appd at sign-in, optionally running Start All. Closing the window keeps appd and its Apps running in the tray.
- **Apps**: one App is one long-running command with its key, working directory, environment and optional Port (`pnpm dev`, `uv run fastapi dev --port $PORT`, `cargo run`). appd runs the command in your login shell (`$SHELL -l -c`; `cmd.exe` on Windows) and stops the whole process tree on demand.
- **Start All and Dependencies**: start every App in dependency order, wait for each Dependency to be Running or Exited, and stop everything in reverse.
- **Port readiness**: an App with a Port counts as Running once the Port accepts connections. If the Port is taken, appd says who holds it.
- **Ports view**: every TCP listener on the machine, attributed to a Run or shown as an Unmanaged Listener.
- **Logs**: each Run keeps its output in memory and on disk. All apps merges every App's logs, each line prefixed with its App Key.
- **Environment and Secrets**: shared variables, per-App overrides and named Environment Profiles. Any variable can be a Secret: masked in the app, stored in `config.json` like the others.
- **Configuration**: one `config.json` in appd's storage holds every App, the shared environment, Environment Profiles and the app's settings. Export Configuration writes the whole file; Import Configuration validates and replaces it. See [docs/configuration.md](docs/configuration.md).
- **Command line**: control the same Apps and storage as the app: `apps`, `ps`, `status`, `stats`, `logs`, `start`, `stop`, `restart`, `up` and `down`. `up` runs Apps in the foreground until Ctrl-C; `start` runs them in the background.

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
appd apps                         # every App
appd ps [app] [-a]                # running Apps; -a includes the rest
appd status [app]                 # which Apps are running
appd stats [app…] [--no-stream]   # CPU and memory, all running Apps by default
appd logs <app>                   # the latest Run's output
appd start [app…]                 # start in the background
appd stop [app…]                  # stop running Apps
appd restart [app…]               # stop and start again
appd up [app…]                    # run in the foreground; Ctrl-C stops everything
appd down [app]                   # stop one App, or every App
```

With no App names, `start` and `up` act on every App not excluded from Start All, while `stop`, `restart` and `down` act on every App. Apps are matched by their keys, or by letters in order: `appd up ap` finds `api`, `appd up wb` finds `web`. See [core/README.md](core/README.md#the-appd-command) for more.

## LAN access

One appd can drive another appd on the same local network:

1. On the host, open **Settings › Remote**, set an access password, and turn on **Allow LAN access**. The address shown is the one the other computer connects to, e.g. `192.168.1.20:47820`.
2. On the other computer, open **Settings › Remote** (or the server picker in the sidebar) and choose **Add Server…**. Enter that address and the password.
3. The app then shows the host's Apps and Ports, and edits and start/stop actions happen there.
4. While connected, **Files** in the sidebar browses the host's folders: upload files or folders (including a `.zip` archive such as a build's `dist\cvs-server.zip`), create and delete folders or files, and choose **Extract Here** on a `.zip` to extract it into the folder that holds it. Stop Apps that use the files before replacing them; extracting replaces same-named files and leaves other files in place.

The server address and password are kept in the `settings` block of the connecting computer's `config.json`. Passwords are stored in plain text, like Secrets in the configuration, and LAN traffic is plain TCP without encryption for now, so only use this on a trusted local network. Windows may ask to let appd through the firewall the first time; allow **Private networks**.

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

The storage root holds one `config.json` with every App and its environment, the shared `environment`, Environment Profiles, the active Profile, and the desktop app's settings. Secret values are kept with the other variables in `config.json`; they are masked in the app but **written in plain text**, so anyone who can read your files can read them. Earlier versions kept one `projects/<PROJECT-ID>.json` per Project, a separate desktop `settings.json`, or a schema-2 `config.json`; those files are read once on the first launch and migrated into `config.json`, and the old project and settings files are left untouched.

## Platform notes

- **Linux tray**: the tray icon uses AppIndicator. Stock GNOME needs the AppIndicator and KStatusNotifierItem Support extension; without a tray, closing the window still leaves Apps running and launching appd again opens it.
- **Linux AppImage**: AppImage builds rely on the system's WebKitGTK and tray libraries, as listed under Build from source.
- **Secrets**: Secret values are stored in `config.json` in plain text on every platform in this fork; see [Data](#data).

## Known gaps in this fork

- **WSL**: not supported. Apps run on Windows itself; a schema-2 file's WSL target is dropped when it migrates.
- **Coding agents**: the app doesn't connect Claude Code, Cursor or Codex, and the core no longer serves an `mcp` command.
- **Updates**: no updater, no update notices, no update feeds.
- **macOS**: not built or supported.

## License

MIT, see [LICENSE](LICENSE). appd is a fork of localhost by Marcel Losso; the original copyright and licence are kept.
