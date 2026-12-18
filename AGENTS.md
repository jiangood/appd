# AGENTS.md

How appd works, the words it uses, and the rules every change keeps. Read it before changing anything, whether you are a person or a coding agent. The user-facing docs are `README.md` and `docs/configuration.md`.

## The product

appd remembers how each of a developer's local projects runs, starts it when they sign in, and gives them one place to start, stop and watch it from the tray or the command line. A Project is configured once; from then on the developer opens appd, picks the Project and starts what they need, instead of a desktop full of terminal tabs.

> Open any project and immediately know how to run it.

appd is a fork of [localhost](https://github.com/marcellosso/localhost). It ships a Tauri app for Windows and Linux (an NSIS installer, `.deb`, `.rpm` and AppImage) and the `appd` command bundled with it, all downloaded from GitHub Releases. There is no macOS app, no Homebrew cask, no npm package, no website and no updater. The core's macOS code paths remain for tests; Windows and Linux are the supported runtimes.

appd is **not** a bootloader, a CI runner, a Docker Desktop replacement, a container or Kubernetes tool, a production or remote-server dashboard, an IDE, a terminal emulator or a cloud service. Docker is just one way a Service may run. Node, Python, Bun, Cargo, Compose and plain shell commands all feel equally natural.

### Principles

- **Project-first, not process-first.** People think in "My SaaS", not in PIDs. Processes are details under a Project and its Services.
- **Local-first.** Configuration, logs and state live on the machine. No account, no backend, works offline.
- **Commands are universal.** A Service is a working directory, a command line and an environment. Knowledge of a runtime may shape a *suggestion*, never how a Service runs.
- **Native and immediate.** Fast to launch, keyboard first, the platform's menus, windows and accessibility.
- **Useful before clever.** Solve forgotten commands and terminal clutter very well before anything fancier.
- **Beautiful is functional.** State, hierarchy and errors must read at a glance.
- **Nothing silent.** No automatic restarts, no Suggestions applied without review, no files written into the user's Project, no configuration rewritten behind their back.

## Repository

```text
core/                    Cargo workspace: the UI-free core
  engine/                Projects, Runs, logs, environment, Listeners, detection, persistence
  cli/                   the `appd` command
apps/desktop/            the Windows and Linux app (Tauri 2)
  src/                   React + TypeScript UI; src/bindings.ts is generated, never edited
  src-tauri/             Rust shell hosting the core
  build-appd.ps1         builds the Windows NSIS installer
  build-appd.sh          builds the Linux .deb, .rpm and AppImage
scripts/                 package checks, e.g. check-linux-packages.sh
docs/configuration.md    the Project file format (user-facing)
```

## Vocabulary

The code, the UI and the docs use the same words. Use these, and avoid the alternatives listed.

| Term | Meaning | Avoid |
|---|---|---|
| **Project** | One local development project, rooted at a folder, grouping the Services needed to work on it. | stack, workspace, app, repo |
| **Service** | One independently manageable long-running command of a Project: working directory, command line, environment. Never inherently "a Node service". | process, task, job, script |
| **Compose service** | A service declared in a Docker Compose file. One Service may run one or many. | plain "service" |
| **Key** | The short, stable slug of a Project or Service (`my-saas`, `api`). Project Keys are unique app-wide, Service Keys within their Project. The **name** is the free-form label. | slug, id |
| **Project Configuration** | Everything appd remembers about a Project. Stored by appd, never in the Project's folder. | config file, manifest |
| **Project file** | The YAML file Export writes and Import reads, Secrets and their values included. | export, manifest |
| **Dependency** | A Service of the same Project that must be Running, or have Exited, before another starts. | requirement, prerequisite |
| **Environment Profile** | A named set of variables (Development, Testing) for a whole Project; at most one is active. | env, mode, stage |
| **Secret** | A variable masked in the app; its value is kept with the other variables, in plain text. Any variable on any layer can be one. | credential |
| **Port** | The one TCP port a Service is expected to listen on. It decides when the Service is Running and where its URL points. Other ports it opens are not its Port. | listening port |
| **Suggestion** | A Service proposed by scanning a folder, applied only once the user checks it. | detected service |
| **Run** | One execution of a Service, launch until its whole process tree has ended. A Service has at most one active Run. | process, session, instance |
| **Execution Target** | Where a Project's Services run: this machine. A stored WSL target is legacy and unsupported. | host, runtime, environment |
| **Listener** | Any process listening on a TCP port, attributed to a Run, to a Project (its working directory is inside the folder), or to nobody. | port owner |
| **Unmanaged Listener** | A Listener that belongs to no Run and no Project. appd can show and stop it, never adopt it. | rogue, stray |
| **Orphan** | A process tree left from a Run of an appd session that ended unexpectedly. Never re-adopted as Running. | zombie, leftover |
| **Origin** | Who asked for a change: main window, tray or CLI. | source, actor, caller |
| **Service State** | Exactly one of the six states below. | status (in the UI) |

| State | Meaning |
|---|---|
| **Stopped** | Never started, or deliberately stopped, whatever exit code the stop produced. |
| **Starting** | A start was requested: waiting for Dependencies, or launched and not yet up. |
| **Running** | A Run is alive and has passed Starting. |
| **Stopping** | A stop was requested and the process tree hasn't fully ended. |
| **Exited** | The Run ended on its own with exit code 0. |
| **Failed** | The Run ended on its own unsuccessfully, or couldn't launch. |

## How it behaves

These are product rules, not implementation details. A change that breaks one needs an issue first.

**Running a command**
- A command line is one string. On Windows it runs as `cmd.exe /s /c "<command line>"` in a kill-on-close Job Object, with the user's environment read fresh from the registry at every start. On Linux it runs as `$SHELL -l -c "<command line>"` in a new session and process group, so the user's login profile applies. There is no arguments field and no per-language runner.
- A Run's environment, later layers winning: the user environment as a new sign-in would see it (on Windows; elsewhere the login shell's environment) → Project variables → Service variables → the active Environment Profile → `PORT`. Plus `FORCE_COLOR=1`, `CLICOLOR_FORCE=1`, `PYTHONUNBUFFERED=1`, because output goes through pipes.
- stdout and stderr are separate pipes, not a PTY. Lines over 64 KB arrive in pieces cut at a UTF-8 boundary; invalid UTF-8 shows as U+FFFD.

**States**
- Without a Port, a Run is Running after 1.5 s alive. With a Port, once the Port accepts connections; after 30 s it is Running anyway, with a warning that clears when the Port opens.
- Dying during Starting is Failed, with the output visible. Exiting 0 during Starting is Exited (one-shot steps such as migrations).
- A requested stop always ends in **Stopped**. Stopping a Service that already Exited or Failed is how its outcome is dismissed: the Run and its logs are kept. Stop All does it for the whole Project.
- Stop sends Ctrl-Break, then terminates the whole Job Object on Windows; on Linux it sends SIGINT to the process group, SIGTERM after 5 s, then SIGKILL after 3 more. The Service stays Stopping until the whole tree is gone, and the log says when it had to be forced.
- Failed carries a typed reason (`CommandNotFound`, `PortConflict`, `DependencyFailed`, `DockerDaemonUnavailable`, …) or the exit code or signal. Docker's "daemon not running" is diagnosed from the output after the fact, never pre-checked.

**Dependencies**
- Starting a Service starts its Dependencies first and waits until each is Running or Exited. Start All goes in dependency order; Stop All in reverse.
- Stopping or restarting a Service leaves its dependents alone. If a Dependency fails, dependents don't start and say why.
- "Not in Start All" skips a Service unless something being started depends on it. Cycles are rejected when edited.

**Ports**
- The Port reaches the command only as `PORT=<port>` (`%PORT%` in cmd). appd never rewrites command lines or knows framework flags at runtime.
- If the Port is taken, the start Fails with `PortConflict`, naming who holds it; appd never moves a Service to another port.
- A blocked start shows who holds the port and offers Stop it and start, Start on <next port>, or Cancel.
- Open in Browser: the configured URL with its port moved to the Run's, else `http://localhost:<port>`, else the first local URL the Run printed (`0.0.0.0` shown as `localhost`).
- Listeners are scanned on demand and polled about every 2 s only while a view shows them. appd refuses to stop itself, launchd jobs, Windows services and Docker's backend.

**Configuration**
- Configuration changes apply on the next start. A running Service whose launch configuration changed shows "Restart to apply". Nothing restarts on its own.
- Project Configuration is one JSON file per Project in appd's storage, written atomically. An unreadable file is moved aside as `<name>.unreadable`, reported at launch and never loaded or overwritten; a file from a newer version is left in place.
- Secret values are kept with the other variables in the Project Configuration and in Project files, in plain text; only the app's masking sets them apart. Starting a Run reads nothing from elsewhere.
- Removing a Service or Project stops it first and deletes its logs. The Project's folder is never touched.

**Logs**
- Each Run keeps an in-memory buffer of 10,000 lines for viewers and a log file. The last 5 Runs per Service are kept, up to 10 MB each with rotation. "All services" is a merged view at read time, each line prefixed with its Service's Key. Clearing empties buffers, never files.

**Sessions**
- Closing the window keeps the app and its Services running; the tray shows them. Quitting asks first when anything is active, then stops everything in parallel.
- Every window of the app and the `appd` command drive one shared core per storage root, so they see the same Runs. The core listens on a Unix socket (`appd.sock`) on Linux, or a named pipe on Windows. When a client disconnects, the core stops the Runs nobody needs any more: none while the app is connected, else those no remaining client started (with their Dependencies). It exits once no client has been connected for 10 s.
- Each active Run is recorded on disk (pid, process group, start time). At the next launch, survivors are offered as Orphans: Stop them (default) or Leave them.

**Start at login**
- Settings can start appd when the user signs in, hidden in the tray, and optionally run Start All for every Project. Both are off until the user turns them on. A start at login never shows the main window.
- The login item goes through `tauri-plugin-autostart` on Windows and Linux; the app receives `--autostart` and does not open the main window for it.

**Detection**
- Scanning only reads: no network, nothing written. It looks at the root, folders up to two levels deep (skipping dependency, build and hidden folders) and folders detectors declare (workspace packages, Cargo members).
- Detectors (Node, Compose, Python, Cargo) are small and independent and return plain command lines. Every Suggestion is reviewed: likely ones checked, the rest folded away, each editable before anything is saved.

**Project files**
- One YAML file per Project, written by a built-in emitter and read by a strict built-in reader (`docs/configuration.md`). Same Configuration, same file; unknown fields are errors; export → import → export is identical.
- Import always goes through a review. On a Key clash: Replace (keeps the Project's identity and logs) or Keep both (a free Key such as `my-saas-2`).

## Architecture

```text
                      engine (Rust)
   Projects · Runs · logs · environment · Listeners · detection
                          │
      ┌───────────────────┴────────────────────┐
  Tauri app                              appd CLI
  Windows + Linux, links the crates      same crates
      └─────────┬─────────┘
          the shared core: one per user, on a local socket
          (Unix socket on Linux, named pipe on Windows)
```

All state, process management, logs and persistence live in the core, which never depends on a UI toolkit. The app only draws and turns user actions into core calls. Its API is shaped so any client, in-process or over IPC, drives the same core:

- **async, on tokio**; every public type is `Send + Sync`, and serializable where it is data;
- **snapshots plus events**: clients read the current state and subscribe to a stream of changes, taken together so nothing falls between them;
- **every state-changing call takes an `Origin`**;
- **failures are `AppdError`**, a typed enum, never strings; `message()` is the user-facing text;
- **identity**: Projects and Services have a UUID and a Key. Internal references (Dependencies, log files) use UUIDs; Keys are for people and the CLI.

| Piece | Job |
|---|---|
| `ProjectLibrary` | Validates and saves the Project Configuration (`storage`), resolves a Run's variables. |
| `ServiceManager` | Starts, stops and restarts Services, one operation at a time per Service, in call order. Owns Service States, Dependencies, Start All / Stop All, Port readiness and moves. |
| `ProcessTree` | One Run's processes: launch, separate stdout/stderr pipes, stopping the whole Job Object on Windows or process group on Linux. |
| `LogStore`, `LogBuffer` | Each Run's output: in-memory buffer and rotated file. |
| `RunRegistry` | Records active Runs on disk, to find Orphans. |
| `Targets`, `remote` | Where each Project runs, behind one interface: this machine through the shared core. |
| `remote::shared` | The shared core: the `remote` protocol on a Unix socket in the storage root on Linux, or a named pipe named after it on Windows, started by its first client, one per storage root. Decides which Runs a disconnecting client takes with it. |
| `listener` | Finds Listeners (`GetExtendedTcpTable`, `/proc`, libproc) and attributes them. |
| `ProjectScanner` + detectors | Reads a folder and returns Suggestions. |
| `ProjectDocument` | The YAML Project file. |
| `platform` | What differs per OS, behind small traits: launching and stopping, Listener scans, process start times and usage, storage paths. |

**The desktop bridge.** `apps/desktop/src-tauri/` exposes typed commands and events; `src/bindings.ts` is generated from them and the core's types (its `specta` feature) by `cargo test` in `src-tauri/`. The UI receives a snapshot, then diffs; log lines arrive in batches at most once per frame.

**The app.** `AppModel` in the Rust shell owns the core and turns UI actions into core calls; views read it and never own processes or Runs. Every action has a command-palette entry and a shortcut.

## Platforms

| | Windows | Linux |
|---|---|---|
| App | Tauri: per-user NSIS installer | Tauri: `.deb`, `.rpm`, AppImage |
| Command | `cmd.exe /s /c` | `$SHELL -l -c` |
| Process tree | kill-on-close Job Object | session + process group |
| Listeners | `GetExtendedTcpTable`, working directory from the PEB | `/proc/net/tcp{,6}` + `/proc/<pid>/fd` |
| Memory shown | private bytes | PSS (`smaps_rollup`) |
| Storage | `%APPDATA%\appd` | `$XDG_DATA_HOME/appd` (default `~/.local/share/appd`) |
| Tray | notification area | AppIndicator |
| Shared core | named pipe `\\.\pipe\appd-<hash>`, DACL for the user only | Unix socket `appd.sock` in the storage root, mode 0600 |
| CLI location | `appd.exe` beside `appd-app.exe` | `/usr/bin/appd` in `.deb` and `.rpm`; inside the AppImage |

The storage layout and the JSON schema must never change: existing users' data depends on them. `core/engine/tests/swift_compatibility.rs` checks files written by earlier versions.

The macOS code paths remain so the core builds and its unit tests run there; macOS is not a shipped app.

## Decisions

The hard-to-reverse choices, and why. Changing one is an issue and a discussion first.

- **One Rust core for every client.** Windows is where the hardest code lives (Job Objects, console control events, TCP tables), and Rust is first-class there; Linux uses the same core with process groups and `/proc`. The Tauri app links the crates directly.
- **One shared core per user, on a local socket.** Every client of a user must see the same Runs, so they drive one core in the background: a Unix socket in the storage root on Linux, or a named pipe named after the storage root on Windows. On Windows, pipe names are shared by every user, so the core takes its name only if it is free, the pipe admits only the user, and each end checks that the other runs as the user. Runs belong to the core, not to a connection: a client disconnecting stops only what no one else needs, and an open app needs everything it shows.
- **Tauri on Windows and Linux.** Native enough, small, and avoids Electron's size. The cost is WebView2 on Windows and WebKitGTK on Linux; the UI stays thin and all logic is in the core.
- **cmd.exe on Windows, `$SHELL -l -c` on Linux.** GUI apps don't inherit the `PATH` set by version managers; the login shell applies it on Linux, and the environment is rebuilt from the registry on Windows. Stdin is `NUL` on Windows, so "Terminate batch job (Y/N)?" never waits.
- **Windows Runs in Job Objects, stopped with Ctrl-Break; Linux Runs in process groups, stopped with signals.** A job holds the whole tree and dies with the core even on a crash. Ctrl-Break needs a shared console, so the core attaches once to a hidden one. Linux sends SIGINT, SIGTERM and SIGKILL to the session's process group. The shared core breaks away from its starting client's job or session, so it outlives it.
- **Configuration stored by appd, not in the Project folder.** Writing into users' repos is a surprising side effect. The Project file is the explicit bridge.
- **Pipes, not a PTY.** Keeping stderr distinct matters for failures. The colour hints make up for the missing terminal.
- **`$PORT`.** It is the existing convention, needs no parser and works the same from any client. A start never rewrites the configuration.
- **Run stats sampled on request.** Nothing is sampled unless a stats popover is open or the inline monitor is on (every 1.5 s). The tree includes descendants that left the session. Memory is each platform's honest number.
- **One release channel: GitHub Releases.** The Windows NSIS installer and the Linux `.deb`, `.rpm` and AppImage (each bundling the `appd` command) are built from a tag and attached to the release. No updater, no Homebrew, no npm package, no website: fewer moving parts and nothing to keep in step across channels.
- **One `appd` command, one app binary.** The desktop binary is `appd-app` so the bundled command can be `appd` in `/usr/bin` on Linux and beside `appd-app.exe` on Windows. The CLI is a sidecar built from `core/cli` and stamped with the release version through `APPD_VERSION`.
- **Not sandboxed.** Sandboxes can't run arbitrary host commands or manage process trees and Job Objects.

## Design

The look is "Graded glass": dense, calm, light and dark. **No Liquid Glass.**

- **Glass steps down left to right**: the sidebar is most translucent, the Services column lighter, the log always opaque. Under Reduce Transparency, or with translucency off, every surface is solid.
- **Colour has a job**: one accent for primary actions and selection; green, orange, red and grey only for Service State; each Service has a stable colour by its position in the Project, used wherever it appears (row, log prefix, tray, Ports).
- **State glyphs carry state by shape**: a dot with a halo (Running), a pulsing ring (Starting, Stopping), a diamond (Failed), a hollow ring (Stopped, Exited).
- **Monospace is a voice**: Keys, ports, commands and paths are always monospaced.
- **Primary actions are labelled**; icon-only controls name their shortcut in a tooltip; rare actions live in `⋯` and context menus.
- Colours live in `apps/desktop/src/styles/tokens.css`, with views never hard-coding colours.
- The tray is a quick control, not a second app: Projects with an active or Failed Service plus favourites, their Services' Start / Stop / Restart / Open, Start All / Stop All, and a red dot while anything is Failed. Configuration, environment and logs stay in the main window.

## Accessibility

Part of done, on every change.

- A Service row, Project row, Listener row and tray Service are each one screen-reader element: the name as label; state, summary, Port and command as value; the buttons as its actions. Icon buttons name what they act on ("Stop Web").
- A Service settling (Running, Exited, Failed, Stopped) is announced, with its Project when that isn't the selected one; Failed interrupts. Starting and Stopping aren't announced, so Start All isn't a stream of speech.
- Everything works from the keyboard: a command palette (Ctrl+K) that shows each action's shortcut, and arrow keys across the columns.
- Text meets WCAG AA in both appearances (4.5:1, glyphs 3:1), also on selected rows and tinted pills.
- Reduce Motion turns movement off (chevrons, growing rows, the pulsing ring); fades stay.

## Performance

The log must stay smooth with very chatty Services. Lines never cross to a UI one at a time: the core keeps the buffers and the app takes batches at most once per frame and renders only the visible rows. `apps/desktop/scripts/log-perf.sh` measures it on Linux under WebKitGTK; keep the batching path intact.

## Writing code

- **Match the surrounding code**: its naming, idioms and comment density. Doc comments say *why*, not *what*; don't restate a name, narrate history or cite issue numbers.
- **Few dependencies.** Each crate is justified on its own. Adding one needs an issue first. Beyond `serde_json`, manifests (TOML, YAML) and Project files are read and written by small built-in readers.
- **Rust**: `cargo fmt`, and `cargo clippy --all-targets -- -D warnings` clean.
- **TypeScript**: strict; `pnpm typecheck` and `pnpm test` clean. Never edit `src/bindings.ts`.
- **Tests**: new core behaviour comes with tests, against **real processes** (commands that fork, trap signals, flood output, exit with codes; Python fixtures on Windows). Don't mock the process layer. Waits get generous timeouts: CI machines are slow. The desktop UI uses Vitest. There are no end-to-end UI tests: check UI changes by running the app in light and dark, and with a screen reader for anything interactive.
- **User-facing text** is short and plain, uses the vocabulary above, and says what to do next when something goes wrong. Errors are worded once, in the core.

## Verifying a change

Needs Rust 1.90 or later with clippy and rustfmt, Node 22, pnpm 10. On Windows also the WebView2 runtime and the Visual Studio C++ build tools; on Linux the WebKitGTK/AppIndicator packages listed in `README.md`.

```sh
cd core && cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check

cd apps/desktop && pnpm typecheck && pnpm test
pnpm build && (cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check)

cd apps/desktop && ./build-appd.sh     # Linux packages, when packaging changed
cd apps/desktop && .\build-appd.ps1   # Windows installer, when packaging changed
```

Run only what the change touches. `cargo test` in `src-tauri/` regenerates `src/bindings.ts`; commit it. Try changes without touching real data with `APPD_STORAGE_ROOT`.

The core's `cli` integration tests use `/bin/sh` and Unix process groups, so they don't run on Windows; use the unit tests and the desktop app's checks there. On Linux the `listener` tests need `nc` (netcat) and the CLI tests need `/bin/sh`.

## Workflow

- Branch from `main`, one topic per branch; open a PR that says what changed and why, how it was checked, and what was left out.
- Commits are kept as written (merge commits, no squash): one line saying what the commit does.
- Releases are tags plus a GitHub Release; see [RELEASING.md](RELEASING.md).
