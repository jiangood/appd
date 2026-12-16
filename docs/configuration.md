# Project file reference

appd keeps each Project's configuration in its own storage, never in your project folder. To move a Project to another machine, keep it in a dotfiles repo or share it with a teammate, export it as a **Project file**: one YAML file per Project.

- **Export Project…** (the Project's `⋯` menu) writes the selected Project to a file you choose.
- **Import Project…** (the `+` menu in the sidebar) reads one, validates it, and shows what it contains before anything is added.

You can also write a Project file by hand and import it.

## Example

```yaml
name: My SaaS
key: my-saas
path: ~/Code/my-saas
variables:
  LOG_LEVEL: debug
secrets:
  SENTRY_DSN: https://sentry.example/1
services:
  database:
    name: Database
    command: docker compose up postgres
    cwd: .
    port: 5432
  api:
    name: API
    command: uvicorn app.main:app --reload --port $PORT
    cwd: api
    port: 8000
    depends_on:
      - database
    variables:
      DATABASE_URL: postgres://localhost:5432/app
    secrets:
      STRIPE_KEY: sk_test_123
  web:
    name: Web
    command: pnpm dev
    run_before: nvm use
    restart_time: "03:00"
    cwd: web
    port: 3000
    url: http://localhost:3000/admin
    start_all: false
    depends_on:
      - api
profiles:
  Development:
    variables:
      NODE_ENV: development
  Testing: {}
active_profile: Development
```

## Fields

### Project

| Field | Required | Value |
|---|---|---|
| `name` | yes | The display name. |
| `key` | yes | The Project's Key: lowercase letters and digits in groups separated by single hyphens (`my-saas`), at most 64 characters. Unique among your Projects. |
| `path` | yes | The Project's folder, absolute. `~` stands for your home folder; export writes it that way. A Windows path (`C:\Code\shop`) for a Project that runs on Windows itself. |
| `variables` | no | Environment variables for every Service: `NAME: value` lines. |
| `secrets` | no | Secrets for every Service: `NAME: value` lines. Their values are masked in the app but **written in plain text**, here and in the stored configuration. |
| `services` | no | The Services, keyed by their Key (below), in the order they appear in the app. |
| `profiles` | no | Environment Profiles, keyed by name (below). |
| `active_profile` | no | The name of the active Profile. It must be one of `profiles`. |

### Service

Each entry under `services` is keyed by the Service's Key (same rules as the Project's; unique within the Project).

| Field | Required | Default | Value |
|---|---|---|---|
| `command` | yes | | The command line, run as `$SHELL -l -c "<command>"` in the working directory (`cmd.exe /s /c "<command>"` for a Project on Windows itself). |
| `run_before` | no | none | A command line run first, in the same shell as `command`, so what it sets applies to it: `nvm use`, `source ./env.sh`, `direnv export bash`. If it fails, `command` doesn't run, the Service is Failed and its log says “Run before failed”. See [Run before](#run-before). |
| `restart_time` | no | none | A local time of day, `HH:MM` in 24-hour form (e.g. `"03:00"`). Every day at that time the Service is restarted if it is Running; see [Scheduled restart](#scheduled-restart). |
| `name` | no | the Key | The display name. |
| `cwd` | no | `.` | The working directory, relative to the Project's `path` (`web`, `packages/api`, `../shared`). `.` is the Project folder. Absolute paths and `~` aren't allowed. |
| `port` | no | none | The Service's Port, 1–65535. The command gets the actual port as `$PORT` (`%PORT%` in cmd), and the Service counts as Running once it accepts connections. |
| `url` | no | none | An `http` or `https` URL for Open in Browser. Its port is replaced by the actual port of the Run. Without one, Open in Browser uses `http://localhost:<port>`. |
| `start_all` | no | `true` | `false`: Start All skips this Service (shown as **Manual** in the app), unless something being started depends on it. |
| `depends_on` | no | none | Keys of Services of this file that must be Running (or have Exited) before this one starts, as a list. |
| `variables` | no | none | The Service's own environment variables. |
| `secrets` | no | none | The Service's own Secrets, as `NAME: value` lines. |

### Environment Profile

Each entry under `profiles` is keyed by the Profile's name (any text, unique within the file). It has `variables` and `secrets`, both optional; write `{}` for a Profile with neither.

### Variables and Secrets

On every layer (Project, Service, Profile):

- `variables` is a mapping of names to values. A name is a portable shell name: letters, digits and `_`, not starting with a digit. Values are always text: `PORT_OFFSET: 10` is the text `10`. An empty value (`DEBUG:` with nothing after it) is the empty text.
- `secrets` is a mapping of names to values, like `variables`. A Secret is a variable the app masks: its value is written in the Project file and in the stored configuration **in plain text**, so keep the file to yourself. It keeps its value across an export and import.
- A name can't be both a variable and a Secret on the same layer.

When a Service starts, its environment is built from (later ones win): the login shell's environment, the Project's variables, the Service's, then the active Profile's. `PORT` is set when the Service has a Port.

### Run before

`run_before` and `command` run in one shell, one after the other, so variables, `cd` and `source` from Run before apply to the command, as when you type both in a terminal. Writing them together in `command` (`source virtualenv/bin/activate && uvicorn …`) still works too. A Run before that fails, or ends the shell with `exit`, stops the Service there: it is Failed with Run before's exit code (`1` on Windows), and the log shows its output followed by “Run before failed with exit code 3, so the command didn’t run”. Run before's time counts as the Service starting: one with a Port is Running once the Port opens, one without after 1.5 s alive, Run before included.

Run before is written for the login shell: `sh` syntax for zsh, bash and other `sh`-like shells, fish's own for fish, and cmd's for a Project on Windows itself.

### Scheduled restart

`restart_time` is one daily time, `HH:MM` in 24-hour form, in the local time of the machine running the Service. At that minute the Service is restarted (stopped, then started with its Dependencies) only if it is Running; a Stopped, Exited, Failed, Starting or Stopping Service is left alone. The restart is the same as Restart in the app: Dependencies it starts are waited for, and Dependents are not touched. A time missed while appd is closed or the computer is asleep is skipped, not caught up, and changing the time does not restart the Service immediately.

## The YAML appd reads

Project files use a small, strict subset of YAML, read by appd itself:

- block mappings (`key: value`, nested by indentation) and lists of single values (`- item`, or `[a, b]` on one line);
- `{}` for an empty mapping;
- plain, `'single-quoted'` and `"double-quoted"` values (with `\"`, `\\`, `\n`, `\t`, … escapes);
- `#` comments.

Anything else is rejected with its line number rather than skipped: multi-line `|` / `>` values, anchors and aliases, tags, lists of mappings, nested `{…}` / `[…]`.

Unknown fields are errors too, so a typo (`dependson:`) can't silently do nothing. A field defined twice is an error.

## How export writes it

- Fields at their default are left out (`cwd` is always written), and variables and Secrets are sorted, so the same configuration always gives the same file: export, import and export again gives an identical file.
- Values that another YAML reader could take for something else than text (`true`, `no`, `8080`, `~`, a leading `-` or `#`, …) are written in double quotes.
- What isn't exported: internal identifiers, the Projects' order in the sidebar, whether a Project is a favourite, the app's settings, and logs.

## Importing

The import review shows the Project's Services, its environment and its Secrets, and checks the file with the same rules as the app's editors: Keys, working directories, ports, URLs, Dependencies (a Key no Service has, or a cycle such as `api → web → api`) and the active Profile. An invalid file is rejected with what is wrong and where, for example “Line 27, services › web › depends_on: No service in this file has the key “ap”.”

- **Folder**: prefilled from `path`. If that folder isn't on this computer, choose where the Project is.
- **Key already used** by one of your Projects: choose
  - **Keep both**: the import gets a free Key (`my-saas-2`); or
  - **Replace**: the existing Project takes the file's configuration and keeps its logs. Services matching by Key and Profiles matching by name keep their logs; Services the file doesn't have are stopped and removed. The review lists them.

Nothing is ever overwritten without choosing Replace.

## Files from earlier versions

Earlier versions wrote a `localhost: 1` line at the top, a `port_can_change` line under a Service, and a `wsl: <distro>` line for a Project in a WSL distro. None is a field of the format any more, so importing such a file fails on it as an unknown field. Delete those lines; a file from a WSL Project also needs its `path` changed to a Windows folder, and then imports as a Windows Project.

Fields added later, such as `run_before`, are only written when set. A file that has them is refused by an older appd, which doesn't know them (unknown fields are errors); update appd there, or remove the fields.
