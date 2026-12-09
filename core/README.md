# appd core (Rust)

The core every appd client shares: Projects, Services, Runs, logs, environment and Secrets. The Windows app and the `localhost` command run on it. How it is organised and the rules it keeps are in [AGENTS.md](../AGENTS.md#architecture).

```powershell
cd core
cargo test                     # unit tests; integration tests need a Unix shell
cargo clippy --all-targets -- -D warnings
cargo fmt
```

## The `localhost` command

`localhost-cli` builds a `localhost` binary on the same core and the same storage as the app:

```powershell
cargo run -p localhost-cli -- projects           # every Project
cargo run -p localhost-cli -- status acme        # which Services are running
cargo run -p localhost-cli -- logs acme [web]    # the latest Run's output
cargo run -p localhost-cli -- up acme [web …]    # run in the foreground; Ctrl-C stops everything
cargo run -p localhost-cli -- mcp                # an MCP server on stdin/stdout
cargo install --path localhost-cli               # put `localhost` in ~/.cargo/bin
```

Projects and Services are named by Key, name, or letters of either in order (`FuzzyMatch`). This fork does not bundle the command with the installer; build it from a checkout when you need it.

`localhost mcp` (`src/mcp/`) speaks JSON-RPC lines on stdin/stdout. It runs Services in the shared core (below), the one the app drives, with `Origin::Agent`. `up` runs its own `ServiceManager` in the foreground; the Runs of such a session are read from the Run records, never started twice or stopped.

## The shared core

The app and `localhost mcp` drive one core in the background, so what one starts is Running in the others (`localhost-core/src/remote/shared/`). It speaks the remote protocol on a named pipe named after the storage root (`\\.\pipe\localhostd-<hash>`); only the user may connect. The first client that needs it starts it from its own executable: `localhost daemon <storage root>`, or the app with `--daemon <storage root>`. A lock file keeps it to one per storage root.

- A client says what it is (`Client`: app, agent, CLI). When one disconnects, the core stops the Runs nobody needs any more: none while an app is connected, else those no remaining client started (a Run's Dependencies count as started by whoever started it).
- It exits once no client has been connected for 10 s, stopping every Run.
- Its standard error goes to `localhostd.log` in the storage root.
- Pipe names are shared by every user, so the core takes the name only while it is free, and each end checks that the other's process runs as the user. A core started by an agent breaks away from the agent's job, so it outlives it.

## Compatibility fixtures

`localhost-core/tests/fixtures/swift-schema-1/` holds storage files written by earlier versions; the core must keep reading them.
