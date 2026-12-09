# AGENTS.md

How appd works, the words it uses, and the rules every change keeps. Read it before changing anything, whether you are a person or a coding agent. `CONTRIBUTING.md` covers building, testing and opening a pull request; the user-facing docs are `README.md` and `docs/configuration.md`.

## The product

appd remembers how each of a developer's local projects runs, starts it when they sign in to Windows, and gives them one place to start, stop and watch it from the tray. A Project is configured once; from then on the developer opens appd, picks the Project and starts what they need, instead of a desktop full of terminal tabs.

> Open any project and immediately know how to run it.

appd is a Windows-only fork of [localhost](https://github.com/marcellosso/localhost). It ships as one Tauri app and one NSIS installer, downloaded from GitHub Releases. There is no macOS or Linux app, no Homebrew cask, no npm package, no website and no updater. The Rust core still contains the Unix code paths it needs to build and test on other platforms, but Windows is the only supported runtime.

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
  localhost-core/        Projects, Runs, logs, environment, Listeners, detection, persistence
  localhost-cli/         the `localhost` command, and `localhost mcp`
apps/desktop/            the Windows app (Tauri 2)
  src/                   React + TypeScript UI; src/bindings.ts is generated, never edited
  src-tauri/             Rust shell hosting the core
  build-appd.ps1         builds the NSIS installer
docs/configuration.md    the Project file format (user-facing)
.github/workflows/ci.yml the Windows CI job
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
| **Project file** | The YAML file Export writes and Import reads, with Secrets by name only. | export, manifest |
| **Dependency** | A Service of the same Project that must be Running, or have Exited, before another starts. | requirement, prerequisite |
| **Environment Profile** | A named set of variables (Development, Testing) for a whole Project; at most one is active. | env, mode, stage |
| **Secret** | A variable whose value lives in Windows Credential Manager, hidden until revealed. Any variable on any layer can be one. | credential |
| **Port** | The one TCP port a Service is expected to listen on. It decides when the Service is Running and where its URL points. Other ports it opens are not its Port. | listening port |
| **Suggestion** | A Service proposed by scanning a folder, applied only once the user checks it. | detected service |
| **Run** | One execution of a Service, launch until its whole process tree has ended. A Service has at most one active Run. | process, session, instance |
| **Execution Target** | Where a Project's Services run: this Windows machine. | host, runtime, environment, agent |
| **Machine** | Another computer whose appd/localhost this app shows and controls, reached over the system's `ssh`. Its Projects, Secrets and Runs stay on it. The UI says "Machine" and "Runs on". | host, server, remote, environment |
| **Forward** | A Port of a Machine made reachable on this computer's loopback, through the SSH connection, so Open in Browser works. Same port number unless that one is taken here. | tunnel, proxy |
| **Listener** | Any process listening on a TCP port, attributed to a Run, to a Project (its working directory is inside the folder), or to nobody. | port owner |
| **Unmanaged Listener** | A Listener that belongs to no Run and no Project. appd can show and stop it, never adopt it. | rogue, stray |
| **Orphan** | A process tree left from a Run of an appd session that ended unexpectedly. Never re-adopted as Running. | zombie, leftover |
| **Origin** | Who asked for a change: main window, tray, CLI, or an agent through `localhost mcp`. | source, actor, caller |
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
- A command line is one string. On Windows it runs as `cmd.exe /s /c "<command line>"` in a kill-on-close Job Object, with the user's environment read fresh from the registry at every start. There is no arguments field and no per-language runner.
- A Run's environment, later layers winning: the user environment as a new sign-in would see it → Project variables → Service variables → the active Environment Profile → `PORT`. Plus `FORCE_COLOR=1`, `CLICOLOR_FORCE=1`, `PYTHONUNBUFFERED=1`, because output goes through pipes.
- stdout and stderr are separate pipes, not a PTY. Lines over 64 KB arrive in pieces cut at a UTF-8 boundary; invalid UTF-8 shows as U+FFFD.
- The Unix code paths (`$SHELL -l -c`, process groups) stay for the core's tests and for development on other platforms; they are not a supported product path.

**States**
- Without a Port, a Run is Running after 1.5 s alive. With a Port, once the Port accepts connections; after 30 s it is Running anyway, with a warning that clears when the Port opens.
- Dying during Starting is Failed, with the output visible. Exiting 0 during Starting is Exited (one-shot steps such as migrations).
- A requested stop always ends in **Stopped**. Stopping a Service that already Exited or Failed is how its outcome is dismissed: the Run and its logs are kept. Stop All does it for the whole Project.
- Stop sends Ctrl-Break, then terminates the whole Job Object. The Service stays Stopping until the whole tree is gone, and the log says when it had to be forced.
- Failed carries a typed reason (`CommandNotFound`, `PortConflict`, `DependencyFailed`, `DockerDaemonUnavailable`, …) or the exit code or signal. Docker's "daemon not running" is diagnosed from the output after the fact, never pre-checked.

**Dependencies**
- Starting a Service starts its Dependencies first and waits until each is Running or Exited. Start All goes in dependency order; Stop All in reverse.
- Stopping or restarting a Service leaves its dependents alone. If a Dependency fails, dependents don't start and say why.
- "Not in Start All" skips a Service unless something being started depends on it. Cycles are rejected when edited.

**Ports**
- The Port reaches the command only as `PORT=<port>` (`%PORT%` in cmd). appd never rewrites command lines or knows framework flags at runtime.
- If the Port is taken, a Run may move to the next free port up to +100 that isn't another Service's Port, when the app setting and the Service's "Port can change" allow it. Never for a Service with dependents, or when the holder is inside the same Project. The move lasts for that Run only; the configuration keeps the Port.
- A blocked start shows who holds the port and offers Stop it and start, Start on <next port>, or Cancel.
- Open in Browser: the configured URL with its port moved to the Run's, else `http://localhost:<port>`, else the first local URL the Run printed (`0.0.0.0` shown as `localhost`).
- Listeners are scanned on demand and polled about every 2 s only while a view shows them. appd refuses to stop itself, Windows services and Docker's backend.

**Configuration**
- Configuration changes apply on the next start. A running Service whose launch configuration changed shows "Restart to apply". Nothing restarts on its own.
- Project Configuration is one JSON file per Project in appd's storage, written atomically. An unreadable file is moved aside as `<name>.unreadable`, reported at launch and never loaded or overwritten; a file from a newer version is left in place.
- Secret values live only in Credential Manager, never in JSON, logs or Project files. The core gets them in memory, at start: only those the Runs being started read.
- Removing a Service or Project stops it first and deletes its logs. The Project's folder is never touched.

**Logs**
- Each Run keeps an in-memory buffer of 10,000 lines for viewers and a log file. The last 5 Runs per Service are kept, up to 10 MB each with rotation. "All services" is a merged view at read time, each line prefixed with its Service's Key. Clearing empties buffers, never files.

**Sessions**
- Closing the window keeps the app and its Services running; the tray shows them. Quitting asks first when anything is active, then stops everything in parallel.
- The app and `localhost mcp` drive one shared core, so they see the same Runs. When a client disconnects, the core stops the Runs nobody needs any more: none while the app is connected, else those no remaining client started (with their Dependencies). It exits once no client has been connected for 10 s.
- Each active Run is recorded on disk (pid, process group, start time). At the next launch, survivors are offered as Orphans: Stop them (default) or Leave them.

**Start at login**
- Settings can start appd when the user signs in, hidden in the tray, and optionally run Start All for every Project. Both are off until the user turns them on. A start at login never shows the main window.
- The login item goes through `tauri-plugin-autostart`; the app receives `--autostart` and does not open the main window for it.

**Machines**
- Add Machine connects first: a Machine is kept only once `ssh <destination> localhost remote --stdio` works, otherwise the typed `MachineProblem` says why and what to do next. The SSH host field suggests the `Host`s of `~/.ssh/config`, read only.
- A lost connection is made again on its own, after 1 s growing to 30 s, or at once when the computer wakes; a problem that won't fix (a host key, a sign-in that needs a prompt, no or an old app there, anything SSH says that appd doesn't recognize) is shown once and waits for Reconnect. Reconnecting never starts or stops a Service.
- A Machine's Projects show below this computer's and act like them: Start, Stop, Restart, logs, Open in Browser, and add, import, edit, remove and favourite through the same editors. Each change is made by the Machine's core (`Origin::Machine`), with its folders picked in appd's own picker (`ListDirectory`) and scanned there; nothing of them, and no Secret typed here, is stored on this computer. While the Machine isn't connected the editors are disabled and say why; nothing is queued. An older version there answers `Unsupported`, and the app says to update it there.
- Open in Browser forwards the Port to the same port here first; if that port is taken here, it says so (`PortConflict`) rather than using another.
- Quitting asks first when Services started from here on another Machine are active: that Machine stops them once the connection ends, unless the app is open on it.

**Detection**
- Scanning only reads: no network, nothing written. It looks at the root, folders up to two levels deep (skipping dependency, build and hidden folders) and folders detectors declare (workspace packages, Cargo members).
- Detectors (Node, Compose, Python, Cargo) are small and independent and return plain command lines. Every Suggestion is reviewed: likely ones checked, the rest folded away, each editable before anything is saved.

**Project files**
- One YAML file per Project, `localhost: 1` at the top, written by a built-in emitter and read by a strict built-in reader (`docs/configuration.md`). Same Configuration, same file; unknown fields are errors; export → import → export is identical.
- Import always goes through a review. On a Key clash: Replace (keeps the Project's identity, logs and matching Secrets) or Keep both (a free Key such as `my-saas-2`).

**Coding agents**
- The desktop app no longer connects Claude Code, Cursor or Codex, and ships no bundled `localhost` command. The core keeps `localhost mcp` in `core/localhost-cli`; it is built from a checkout, not installed.
- `Origin::Agent` and the shared core's client roles remain, so a `localhost mcp` built from this repository can still drive the same Runs as the app.

## Architecture

```text
                 localhost-core (Rust)
   Projects · Runs · logs · environment · Listeners · detection
                          │
      ┌───────────────────┴────────────────────┐
  Tauri app                              localhost CLI
  Windows, links the crates              same crates
      └─────────┬─────────┘
          the shared core: one per user, on a named pipe
```

All state, process management, logs and persistence live in the core, which never depends on a UI toolkit. The app only draws and turns user actions into core calls. Its API is shaped so any client, in-process or over IPC, drives the same core:

- **async, on tokio**; every public type is `Send + Sync`, and serializable where it is data;
- **snapshots plus events**: clients read the current state and subscribe to a stream of changes, taken together so nothing falls between them;
- **every state-changing call takes an `Origin`**;
- **failures are `LocalhostError`**, a typed enum, never strings; `message()` is the user-facing text;
- **identity**: Projects and Services have a UUID and a Key. Internal references (Dependencies, log files, Secret accounts) use UUIDs; Keys are for people and the CLI.

| Piece | Job |
|---|---|
| `ProjectLibrary` | Validates and saves the Project Configuration (`storage`), keeps Secrets in a `SecretStore`, resolves a Run's variables. |
| `ServiceManager` | Starts, stops and restarts Services, one operation at a time per Service, in call order. Owns Service States, Dependencies, Start All / Stop All, Port readiness and moves. |
| `ProcessTree` | One Run's processes: launch, separate stdout/stderr pipes, stopping the whole Job Object. |
| `LogStore`, `LogBuffer` | Each Run's output: in-memory buffer and rotated file. |
| `RunRegistry` | Records active Runs on disk, to find Orphans. |
| `Targets`, `remote` | Where each Project runs, behind one interface: this machine through the shared core. Merges every target's statuses and events. |
| `machine` | Other Machines: `Machines` keeps the list (`machines.json`), keeps each connected over an `ssh` ControlMaster running `localhost remote --stdio` there, and mirrors its Projects and statuses for the app; `relay` is that command's side. Its own versioned protocol, which only grows. |
| `remote::shared` | The shared core: the `remote` protocol on a named pipe named after the storage root, started by its first client, one per storage root. Decides which Runs a disconnecting client takes with it. |
| `listener` | Finds Listeners (`GetExtendedTcpTable`, `/proc`, libproc) and attributes them. |
| `ProjectScanner` + detectors | Reads a folder and returns Suggestions. |
| `ProjectDocument` | The YAML Project file. |
| `platform` | What differs per OS, behind small traits: launching and stopping, Listener scans, process start times and usage, the secret store, storage paths. |

**The desktop bridge.** `apps/desktop/src-tauri/` exposes typed commands and events; `src/bindings.ts` is generated from them and the core's types (its `specta` feature) by `cargo test` in `src-tauri/`. The UI receives a snapshot, then diffs; log lines arrive in batches at most once per frame.

**The app.** `AppModel` in the Rust shell owns the core and turns UI actions into core calls; views read it and never own processes or Runs. Every action has a command-palette entry and a shortcut.

## Platforms

| | Windows |
|---|---|
| App | Tauri: per-user NSIS installer |
| Command | `cmd.exe /s /c` |
| Process tree | kill-on-close Job Object |
| Listeners | `GetExtendedTcpTable`, working directory from the PEB |
| Memory shown | private bytes |
| Secrets | Credential Manager |
| Storage | `%APPDATA%\appd` |
| Tray | notification area |
| Shared core | named pipe `\\.\pipe\localhostd-<hash>`, DACL for the user only |

The Credential Manager service and Secret account names (`io.github.marcellosso.localhost.secret`, `<OWNER-ID>/<NAME>`), the storage layout and the JSON schema must never change: existing users' data depends on them. `core/localhost-core/tests/swift_compatibility.rs` checks files written by earlier versions.

The Unix code paths exist so the core builds and its unit tests run on other platforms; they are not a shipped target.

## Decisions

The hard-to-reverse choices, and why. Changing one is an issue and a discussion first.

- **One Rust core for every client.** Windows is where the hardest code lives (Job Objects, console control events, TCP tables, Credential Manager), and Rust is first-class there. The Tauri app links the crates directly.
- **One shared core per user, on a local socket.** The app and `localhost mcp` must see the same Runs, so every client drives one core in the background: on Windows a named pipe named after the storage root. Pipe names are shared by every user of a Windows machine, so the core takes its name only if it is free, the pipe admits only the user, and each end checks that the other runs as the user before a Secret crosses. Runs belong to the core, not to a connection: a client disconnecting stops only what no one else needs, and an open app needs everything it shows.
- **Tauri on Windows.** Native enough, small, and avoids Electron's size. The cost is WebView2; the UI stays thin and all logic is in the core.
- **cmd.exe, with a fresh environment.** It is everywhere, fast, supports `&&`, runs npm's `.cmd` shims, and is what npm uses. The environment is rebuilt from the registry each start, since a GUI app's inherited one is stale. Stdin is `NUL`, so "Terminate batch job (Y/N)?" never waits.
- **Windows Runs in Job Objects, stopped with Ctrl-Break.** Windows has no process-group signals; a job holds the whole tree and dies with the core even on a crash. Ctrl-Break needs a shared console, so the core attaches once to a hidden one. A core an agent starts breaks away from the agent's job.
- **Configuration stored by appd, not in the Project folder.** Writing into users' repos is a surprising side effect. The Project file is the explicit bridge.
- **Machines through the system's `ssh`, viewed, never merged.** The user already reaches their other computers with `ssh` (keys, agent, `~/.ssh/config`, `ProxyJump`, Tailscale), so appd adds no sign-in, listener or port of its own: one `BatchMode` ControlMaster per Machine runs `localhost remote --stdio` there, and Forwards ride on it, bound to loopback. Host keys are checked as configured and never trusted on the user's behalf. Each Machine keeps its Configuration, Secrets and Runs; changes there are made as `Origin::Machine`, and that Machine's core holds only the Runs the connection started, stopping them when it ends unless an app is open there. Two computers often run different versions, so the Machine protocol is versioned on its own and only grows: unknown requests are answered `Unsupported`, unknown messages skipped.
- **Pipes, not a PTY.** Keeping stderr distinct matters for failures. The colour hints make up for the missing terminal.
- **`$PORT`, and moves scoped to one Run.** It is the existing convention, needs no parser and works the same from any client. A moved port never rewrites the configuration.
- **Run stats sampled on request.** Nothing is sampled unless a stats popover is open (every 1.5 s). The tree includes descendants that left the session. Memory is each platform's honest number.
- **One release channel: GitHub Releases.** The NSIS installer is built from a tag and attached to the release. No updater, no Homebrew, no npm package, no website: fewer moving parts and nothing to keep in step across channels.
- **Not sandboxed.** Sandboxes can't run arbitrary host commands or manage Job Objects.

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

The log must stay smooth with very chatty Services. Lines never cross to a UI one at a time: the core keeps the buffers and the app takes batches at most once per frame and renders only the visible rows. `apps/desktop/scripts/log-perf.sh` is upstream's benchmark; there is no Linux app here, but keep the batching path intact.

## Writing code

- **Match the surrounding code**: its naming, idioms and comment density. Doc comments say *why*, not *what*; don't restate a name, narrate history or cite issue numbers.
- **Few dependencies.** Each crate is justified on its own. Adding one needs an issue first. Beyond `serde_json`, manifests (TOML, YAML) and Project files are read and written by small built-in readers.
- **Rust**: `cargo fmt`, and `cargo clippy --all-targets -- -D warnings` clean.
- **TypeScript**: strict; `pnpm typecheck` and `pnpm test` clean. Never edit `src/bindings.ts`.
- **Tests**: new core behaviour comes with tests, against **real processes** (commands that fork, trap signals, flood output, exit with codes; Python fixtures on Windows). Don't mock the process layer. Waits get generous timeouts: CI machines are slow. The desktop UI uses Vitest. There are no end-to-end UI tests: check UI changes by running the app in light and dark, and with a screen reader for anything interactive.
- **User-facing text** is short and plain, uses the vocabulary above, and says what to do next when something goes wrong. Errors are worded once, in the core.

## Verifying a change

```powershell
cd core && cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check

cd apps/desktop && pnpm typecheck && pnpm test
pnpm build && (cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check)

cd apps/desktop && .\build-appd.ps1   # when the installer itself changed
```

Run only what the change touches. `cargo test` in `src-tauri/` regenerates `src/bindings.ts`; commit it, CI fails if it is stale. Try changes without touching real data with `LOCALHOST_STORAGE_ROOT`.

The core's `localhost-cli` integration tests use `/bin/sh` and Unix process groups, so they don't run on Windows; use the unit tests and the desktop app's checks there.

## Workflow

- Branch from `main`, one topic per branch; open a PR that says what changed and why, how it was checked, and what was left out.
- Commits are kept as written (merge commits, no squash): one line saying what the commit does.
- Releases are tags plus a GitHub Release; see [RELEASING.md](RELEASING.md).
