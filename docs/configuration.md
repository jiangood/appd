# Configuration reference

appd keeps everything it remembers in one JSON file, `config.json`, in its storage root:

- Windows: `%APPDATA%\appd\config.json`
- Linux: `$XDG_DATA_HOME/appd/config.json` (by default `~/.local/share/appd/config.json`)

Set `APPD_STORAGE_ROOT` to use another folder. `config.json` holds the Apps, the shared environment, Environment Profiles, the active Profile and the desktop app's settings. appd never writes configuration into your project folders, and the core validates every change before saving it atomically.

**Export Configuration** (in the Apps toolbar `⋯` menu and command palette) writes the whole `config.json` to a file you choose. **Import Configuration** reads one, validates it, stops running Apps, replaces the configuration and settings, and reloads. See [Export and Import Configuration](#export-and-import-configuration).

## Example

```json
{
  "schemaVersion": 3,
  "apps": [
    {
      "id": "7b0e0d0a-6a0e-4a49-9a2f-1f3c1b2a9d01",
      "key": "api",
      "sortOrder": 0,
      "workingDirectory": "/home/you/code/my-saas/api",
      "commandLine": "uv run fastapi dev --port $PORT",
      "environment": {
        "values": {
          "DATABASE_URL": "postgres://localhost:5432/app",
          "LOG_LEVEL": "debug",
          "STRIPE_KEY": "sk_test_123"
        },
        "secretNames": ["STRIPE_KEY"]
      },
      "dependencies": [],
      "manual": false,
      "port": 8000
    },
    {
      "id": "7b0e0d0a-6a0e-4a49-9a2f-1f3c1b2a9d02",
      "key": "web",
      "sortOrder": 1,
      "workingDirectory": "/home/you/code/my-saas/web",
      "commandLine": "pnpm dev",
      "environment": {
        "values": {
          "VITE_API_URL": "http://localhost:8000"
        },
        "secretNames": []
      },
      "dependencies": ["7b0e0d0a-6a0e-4a49-9a2f-1f3c1b2a9d01"],
      "manual": false,
      "port": 3000,
      "runBefore": "nvm use",
      "restartTime": "03:00"
    }
  ],
  "environment": {
    "values": {
      "LOG_LEVEL": "info",
      "SENTRY_DSN": "https://sentry.example/1"
    },
    "secretNames": ["SENTRY_DSN"]
  },
  "profiles": [
    {
      "id": "c7f2d4f8-2a0b-4a45-9f54-6e7b8c9d0e01",
      "name": "Development",
      "environment": {
        "values": {
          "NODE_ENV": "development"
        },
        "secretNames": []
      }
    },
    {
      "id": "c7f2d4f8-2a0b-4a45-9f54-6e7b8c9d0e02",
      "name": "Testing",
      "environment": {
        "values": {},
        "secretNames": []
      }
    }
  ],
  "activeProfileID": "c7f2d4f8-2a0b-4a45-9f54-6e7b8c9d0e01",
  "settings": {
    "appearance": "system",
    "logFontSize": 12,
    "launchAtLogin": false,
    "startAllOnLogin": false,
    "lanAccess": false,
    "lanPassword": "",
    "servers": [],
    "activeServer": null
  }
}
```

## Fields

### `config.json`

| Field | Required | Value |
|---|---|---|
| `schemaVersion` | yes | The file format version: `3`. A schema-2 file is migrated once; any other version is refused. |
| `apps` | no | Array of [App](#app) objects. Missing means no Apps. Loaded in `sortOrder` then `key` order. |
| `environment` | no | The shared environment for every App: an object with `values` (name to text) and `secretNames` (masked names). Missing means empty. See [Environment and Secrets](#environment-and-secrets). |
| `profiles` | no | Array of [Environment Profile](#environment-profile) objects. Missing means no Profiles. |
| `activeProfileID` | no | The `id` of the active Environment Profile. Must match one of `profiles`; omitted means none is active. |
| `settings` | no | The desktop app's settings and one-time app state. The core keeps this block verbatim when Apps or the environment change. Export includes it and Import replaces it; omitted means the desktop app falls back to defaults. |

### App

Each entry in `apps` is one independently manageable long-running command.

| Field | Required | Default | Value |
|---|---|---|---|
| `id` | yes | | A UUID string identifying the App. Unique in the file; Dependencies use it. |
| `key` | yes | | The App's short stable Key: lowercase ASCII letters and digits in groups separated by single hyphens (`api`, `web`, `my-saas`), at most 64 characters. Unique app-wide. The CLI matches Apps by Key. |
| `sortOrder` | no | `0` | Integer position in the Apps list; lower comes first, ties by `key`. |
| `workingDirectory` | yes | | Absolute path of the directory the command runs in (`/home/you/code/my-saas/web` or `C:\Code\my-saas\web`). A leading `~` stands for your home folder and is expanded; the path is standardized. |
| `commandLine` | yes | | One command line, run as `$SHELL -l -c "<commandLine>"` (`cmd.exe /s /c "<commandLine>"` on Windows). There is no arguments field and no per-language runner. |
| `environment` | yes | | The App's own environment: an object with `values` (name to text) and `secretNames` (masked names). Use empty `values` and `secretNames` for none. |
| `dependencies` | no | `[]` | `id`s of Apps that must be Running, or have Exited, before this App starts. Every id must exist and a cycle is rejected. |
| `manual` | no | `false` | When `true`, Start All (and `appd start` / `appd up` with no names) skips the App unless another App being started depends on it. Shown as **Manual** in the app. |
| `port` | no | none | The one TCP Port the App is expected to listen on, from `1` to `65535`. When set, the command receives `PORT` (`%PORT%` in cmd) and the App is Running once the Port accepts connections. Omit for no Port. |
| `runBefore` | no | none | A command line run first, in the same shell as `commandLine`. See [Run before](#run-before). |
| `restartTime` | no | none | Daily local time, `HH:MM` in 24-hour form (`"03:00"`), at which the App is restarted while Running. See [Scheduled restart](#scheduled-restart). |

### Environment Profile

Each entry in `profiles` is a named environment that applies to every App while it is active.

| Field | Required | Value |
|---|---|---|
| `id` | yes | A UUID string identifying the Profile. Unique in the file; `activeProfileID` refers to it. |
| `name` | yes | Unique name among Profiles, e.g. `Development`, `Testing`. |
| `environment` | yes | An object with `values` (name to text) and `secretNames` (masked names). Use empty `values` and `secretNames` for a Profile with none. |

### `settings`

The core keeps the `settings` block verbatim; the desktop app reads and writes its fields. Common fields are `appearance` (`system`, `light` or `dark`), `logFontSize`, `launchAtLogin`, `startAllOnLogin`, `lanAccess`, `lanPassword`, `servers` (other appd instances to connect to) and `activeServer`. The app also stores its one-time state there (`hasExplainedClose`). Import Configuration replaces this block along with the Apps.

## Environment and Secrets

Every environment layer has the same shape: an object with `values` (a mapping of variable names to text values) and `secretNames` (the names of the variables that are Secrets).

- The shared environment (`environment` at the top level), each App's `environment`, and each Profile's `environment` all have `values` and `secretNames`.
- A Secret is not stored separately: its value lives in `values` **in plain text**, and listing its name in `secretNames` makes the app mask it. Keep exported files to yourself.
- Every name in `secretNames` must have a value in the same layer's `values`.
- Variable names are portable shell names: ASCII letters, digits and `_`, not starting with a digit. Values are always text (`"10"`, `""` for empty).
- A name is either plain or a Secret on one layer; the same name can be a Secret on one layer and plain on another.

When an App starts, its environment is built from these layers, later ones winning:

1. the login shell's environment (on Windows, the user environment read fresh from the registry; elsewhere the login shell's profile);
2. the shared `environment`;
3. the App's `environment`;
4. the active Environment Profile's `environment`;
5. `PORT`, when the App has a Port.

appd also sets `FORCE_COLOR=1`, `CLICOLOR_FORCE=1` and `PYTHONUNBUFFERED=1`, because output goes through pipes.

## Run before

`runBefore` and `commandLine` run in one shell, one after the other, so variables, `cd` and `source` from Run before apply to the command, as when you type both in a terminal. Writing them together in `commandLine` (`source virtualenv/bin/activate && uvicorn …`) still works too. A Run before that fails, or ends the shell with `exit`, stops the App there: it is Failed with Run before's exit code (`1` on Windows), and the log shows its output followed by “Run before failed with exit code 3, so the command didn’t run”. Run before's time counts as the App starting: one with a Port is Running once the Port opens, one without after 1.5 s alive, Run before included.

Run before is written for the login shell: `sh` syntax for zsh, bash and other `sh`-like shells, fish's own for fish, and cmd's on Windows.

## Scheduled restart

`restartTime` is one daily time, `HH:MM` in 24-hour form, in the local time of the machine running the App. At that minute the App is restarted (stopped, then started with its Dependencies) only if it is Running; a Stopped, Exited, Failed, Starting or Stopping App is left alone. The restart is the same as Restart in the app: Dependencies it starts are waited for, and Dependents are not touched. A time missed while appd is closed or the computer is asleep is skipped, not caught up, and changing the time does not restart the App immediately.

## Files from earlier versions

Earlier versions kept one JSON file per Project at `<storage root>/projects/<PROJECT-ID>.json` (schema version 1), and kept the desktop app's settings in `%APPDATA%\io.github.jiangood.appd\settings.json` on Windows or `~/.config/io.github.jiangood.appd/settings.json` on Linux. The previous `config.json` format (schema version 2) called the layers `variables`, kept an App's variables in a flat `environment` map plus `secretNames`, called the Manual flag `isExcludedFromStartAll`, and stored an `executionTarget` (including WSL targets).

On the first launch after updating, appd reads those files once and writes a schema-3 `config.json`:

- Each Project's Services become Apps in the flat list, keeping their ids, keys, working directories, commands, environment, Dependencies, Manual flag and Port. Ordering follows Project order then Service order; duplicate Keys get a suffix such as `web-2`. A stored WSL target is dropped: Apps run on Windows itself.
- If one Project had a shared environment and Profiles, they become the top-level `environment`, `profiles` and `activeProfileID`. If several Projects had their own shared environment, each App's effective variables (shared, Service, active Profile) are folded into that App's `environment`, since there is no per-Project layer any more.
- A schema-2 `config.json` is migrated to the same shape: `variables` becomes `environment` on the top level and Profiles, each App's flat `environment` and `secretNames` become its `environment` object, `isExcludedFromStartAll` becomes `manual`, and `executionTarget` is dropped. Its `settings` keeps only settings the app still uses; the removed first-run onboarding and coding-agent markers are dropped. The migrated file is rewritten as schema 3. Importing a schema-2 file upgrades it the same way.
- The desktop app migrates its earlier `settings.json` into the `settings` block when `config.json` has none yet.

The old project files and `settings.json` are left untouched, but once `config.json` exists it is the only configuration appd reads or writes. The earlier YAML Project file format is gone; there is no per-Project import or export.

## Export and Import Configuration

- **Export Configuration** writes the storage root's `config.json` to a file you choose. If `config.json` has not been written yet, it writes an empty schema-3 configuration. When the app is connected to another appd, Export reads that host's configuration.
- **Import Configuration** reads a file, validates it, stops every running App, replaces `config.json` with the imported file, and reloads both the Apps and the settings. It replaces the whole configuration — Apps, shared environment, Profiles, the active Profile and `settings` — with no merge step or key-clash review. A file that omits `settings` resets the desktop app's settings to their defaults, so export your current `config.json` first if you want to keep them. An invalid file is rejected with what is wrong and the existing configuration is left unchanged.

Export writes canonical JSON: object keys sorted, two-space indentation, a trailing newline, and unset optional fields omitted (`activeProfileID`, `settings`, and each App's `port`, `runBefore` and `restartTime`). An exported file imports back unchanged, and importing then exporting it again produces the same text. A hand-edited file is normalized to the same canonical form on import.

## Validation and errors

appd validates the configuration on load and before every save, and rejects an imported file before touching the existing one:

- `schemaVersion` must be `3`, or `2` when migrating an older file. A file from a newer version is refused and left in place. At launch, a damaged `config.json` that cannot be decoded is moved aside as `config.json.unreadable` (or `.unreadable-2`, …), reported, and never loaded or overwritten; appd starts with an empty configuration.
- Required fields must be present and values must have the listed JSON types; ports are `1`–`65535`, and `restartTime` must be `HH:MM` between `00:00` and `23:59`.
- App Keys must be valid slugs and unique across all Apps; App `id`s must be unique UUIDs; Profile names must be unique.
- `workingDirectory` must be an absolute path; `commandLine` must not be empty.
- Every Dependency id must name an App in the file, and the dependency graph must not contain a cycle (reported as `api → web → api`).
- `activeProfileID`, when present, must name one of the Profiles.
- Every name in a layer's `secretNames` must exist in that layer's `values`; otherwise the App fails to start with a clear error.

Messages name the offending field, key or id so the fix is clear. When the app's editors change a variable, they also reject invalid variable names and duplicate names on a layer before saving.
