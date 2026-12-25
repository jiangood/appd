# appd core (Rust)

The core every appd client shares: Apps, Runs, logs, environment and Secrets. The desktop app and the `appd` command run on it. How it is organised and the rules it keeps are in [AGENTS.md](../AGENTS.md#architecture).

```sh
cd core
cargo test                     # unit tests; integration tests need a Unix shell
cargo clippy --all-targets -- -D warnings
cargo fmt
```

## The `appd` command

`cli` builds an `appd` binary on the same core and the same storage as the app:

```sh
cargo run -p cli -- apps                    # every App
cargo run -p cli -- ps [app] [-a]           # running Apps
cargo run -p cli -- status [app]            # which Apps are running
cargo run -p cli -- stats [app…] [--no-stream]
cargo run -p cli -- logs web                # the latest Run's output
cargo run -p cli -- start [app…]            # in the background
cargo run -p cli -- stop [app…]
cargo run -p cli -- restart [app…]
cargo run -p cli -- up [app…]               # in the foreground; Ctrl-C stops everything
cargo run -p cli -- down [app]
cargo install --path cli                    # put `appd` in ~/.cargo/bin
```

Apps are matched by their keys globally, or by letters in order (`FuzzyMatch`). With no App names, `start` and `up` act on every App not excluded from Start All, while `stop`, `restart` and `down` act on every App. The app bundles the command: `/usr/bin/appd` in the Linux `.deb` and `.rpm`, and `appd.exe` beside the app on Windows. Set `APPD_VERSION` when building it to stamp the app's release version into `--version`.

`up` runs its own `AppManager` in the foreground; the Runs of such a session are read from the Run records, never started twice or stopped. `daemon` runs the shared core the app drives. `start` launches a background `hold` session that drives that shared core and keeps its Runs alive until they are stopped; `stop`, `restart` and `down` drive the same core (or a foreground Run's records). `stats` samples them from their Run records.

## Storage

The storage root holds one `config.json` (schema version 3) with every App, the shared `environment`, Environment Profiles, the active Profile and the desktop app's `settings` block. `storage.rs` validates it, writes it atomically under a lock, and handles Export/Import Configuration. Logs, active Run records and `appd.log` sit beside it.

Earlier versions kept one `projects/<PROJECT-ID>.json` per Project (schema version 1), a separate desktop `settings.json`, and then a schema-2 `config.json` with `variables`, flat App environments and `executionTarget`. Those files are read once on the first launch and migrated into the current `config.json`; old project and settings files are left untouched. Once `config.json` exists it is the only configuration read or written.

## The shared core

The app's windows and the `appd` command drive one core in the background, so what one starts is Running in the others (`engine/src/remote/shared/`). It speaks the remote protocol on a Unix socket in the storage root on Linux (`appd.sock`), or on Windows a named pipe named after the storage root (`\\.\pipe\appd-<hash>`); only the user may connect. The first client that needs it starts it from its own executable: `appd daemon <storage root>`, or the app with `--daemon <storage root>`. A lock file keeps it to one per storage root.

- A client says what it is (`Client`: app, CLI). When one disconnects, the core stops the Runs nobody needs any more: none while an app is connected, else those no remaining client started (a Run's Dependencies count as started by whoever started it).
- It exits once no client has been connected for 10 s, stopping every Run.
- Its standard error goes to `appd.log` in the storage root.
- On Windows, pipe names are shared by every user, so the core takes the name only while it is free, and each end checks that the other's process runs as the user. The core breaks away from its starting client's session, so it outlives it.

## Compatibility fixtures

`engine/tests/fixtures/swift-schema-1/` holds storage files written by earlier versions; `engine/tests/swift_compatibility.rs` checks that they migrate into `config.json` without losing an App. The current `config.json` schema must keep reading existing files.
