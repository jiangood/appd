# appd core (Rust)

The core every appd client shares: Apps, Runs, logs and environment. The desktop app and the `appd` command run on it. How it is organised and the rules it keeps are in [AGENTS.md](../AGENTS.md#architecture).

```sh
cd core
cargo test                     # unit tests; integration tests need a Unix shell
cargo clippy --all-targets -- -D warnings
cargo fmt
```

## The `appd` command

`cli` builds an `appd` binary on the same core and the same storage as the app:

```sh
cargo run -p cli -- ls [app] [--json] [--stats] [--watch]
cargo run -p cli -- logs <app> [--follow|-f] [--lines|-n N] [--clear]
cargo run -p cli -- start [app…]            # in the background
cargo run -p cli -- stop [app…]
cargo run -p cli -- restart [app…]
cargo run -p cli -- add <key> --working-directory <dir> --command <line> [options]
cargo run -p cli -- edit <key> [options]
cargo run -p cli -- remove <key>
cargo run -p cli -- info                    # version, storage root and config.json path
cargo run -p cli -- serve --password-file <file> [--bind ADDR] [--port N]
cargo run -p cli -- service install|uninstall|status [--user] [serve options]
cargo install --path cli                    # put `appd` in ~/.cargo/bin
```

Apps are matched by their keys globally, or by letters in order (`FuzzyMatch`). With no App names, `start` acts on every App that is not Manual, while `stop` and `restart` act on every App. `ls` replaces the earlier `apps`, `ps`, `status` and `stats` commands: it lists every App from the shared core when one is running, with all six App States, Port, PID, uptime, failure reason, awaited Dependencies, a moved Port and "Restart to apply"; `--json` is for scripts, `--stats` adds CPU and memory columns, and `--watch` refreshes every second. `add` and `edit` accept `--port`, `--depends-on`, `--manual`, `--run-before`, `--restart-time` and their `--no-…` unset flags (see `appd --help`). `remove` stops the App first, then removes its configuration and logs.

`logs` prints the latest Run's output and tail; `--follow` subscribes to the shared core's log stream, and `--clear` empties only the in-memory buffer, never log files. There is no CLI import/export: one `config.json` holds the configuration, and `appd info` / `appd version` print its path. The app bundles the command: `/usr/bin/appd` in the Linux `.deb` and `.rpm`, and `appd.exe` beside the app on Windows. Set `APPD_VERSION` when building it to stamp the app's release version into `--version`.

`serve` runs the shared core as a persistent client (`Client::App`, so Runs stay up while it serves) and starts the engine's LAN TCP server (`engine::lan`) with the password read from a file. `service install` writes a systemd unit that runs `appd serve` at boot and keeps it running in the background; `--user` installs a user unit and lingering. The internal `daemon` command runs the shared core the app and CLI drive.

## Storage

The storage root holds one `config.json` (schema version 4) with every App and its environment, and the desktop app's `settings` block. `storage.rs` validates it, writes it atomically under a lock, and handles Export/Import Configuration. Logs, active Run records and `appd.log` sit beside it.

Earlier versions kept one `projects/<PROJECT-ID>.json` per Project (schema version 1), a separate desktop `settings.json`, and schema-2 or schema-3 `config.json` files with Environment Profiles, Secrets and a shared environment. Earlier Project files and old `config.json` files are refused with an error and left untouched; the desktop app still migrates its earlier `settings.json`. Once `config.json` exists it is the only configuration read or written.

## The shared core

The app's windows and the `appd` command drive one core in the background, so what one starts is Running in the others (`engine/src/remote/shared/`). It speaks the remote protocol on a Unix socket in the storage root on Linux (`appd.sock`), or on Windows a named pipe named after the storage root (`\\.\pipe\appd-<hash>`); only the user may connect. The first client that needs it starts it from its own executable: `appd daemon <storage root>`, or the app with `--daemon <storage root>`. A lock file keeps it to one per storage root.

- A client says what it is (`Client`: app, CLI). When one disconnects, the core stops the Runs nobody needs any more: none while an app is connected, else those no remaining client started (a Run's Dependencies count as started by whoever started it).
- It exits once no client has been connected for 10 s, stopping every Run.
- Its standard error goes to `appd.log` in the storage root.
- On Windows, pipe names are shared by every user, so the core takes the name only while it is free, and each end checks that the other's process runs as the user. The core breaks away from its starting client's session, so it outlives it.

## Compatibility fixtures

`engine/tests/fixtures/swift-schema-1/` holds storage files written by earlier versions; `engine/tests/swift_compatibility.rs` checks that they are refused and left untouched instead of migrated. The current `config.json` schema must keep reading files it wrote.
