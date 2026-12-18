# Project file reference

appd keeps each Project's configuration in its own storage, never in your project folder. To move a Project to another machine, keep it in a dotfiles repo or share it with a teammate, export it as a **Project file**: one YAML file per Project.

- **Export Project…** (the Project's `⋯` menu) writes the selected Project to a file you choose.
- **Import Project…** (the `+` menu in the sidebar) reads one, validates it, and shows what it contains before anything is added.

You can also write a Project file by hand and import it.

## Example

```yaml
name: my-saas
environment:
  LOG_LEVEL: debug
secrets:
  SENTRY_DSN: https://sentry.example/1
services:
  database:
    command: docker compose up postgres
    working_dir: /home/you/code/my-saas
    ports:
      - "5432"
  api:
    command: uvicorn app.main:app --reload --port $PORT
    working_dir: /home/you/code/my-saas/api
    ports:
      - "8000"
    depends_on:
      - database
    environment:
      DATABASE_URL: postgres://localhost:5432/app
    secrets:
      STRIPE_KEY: sk_test_123
  web:
    command: pnpm dev
    run_before: nvm use
    restart_time: "03:00"
    working_dir: /home/you/code/my-saas/web
    ports:
      - "3000"
    start_all: false
    depends_on:
      - api
profiles:
  Development:
    environment:
      NODE_ENV: development
  Testing: {}
active_profile: Development
```

The fields follow Docker Compose's names where they can: top-level `name`, then `command`, `working_dir`, `ports`, `environment` and `depends_on`.

## Fields

### Project

| Field | Required | Value |
|---|---|---|
| `name` | yes | The Project's name: lowercase letters and digits in groups separated by single hyphens (`my-saas`), at most 64 characters. Unique among your Projects. It identifies a group of Services, like Compose's top-level `name`. |
| `environment` | no | Environment variables for every Service: `NAME: value` lines, or Compose's list form (`- NAME=value`). |
| `secrets` | no | Secrets for every Service: `NAME: value` lines. Their values are masked in the app but **written in plain text**, here and in the stored configuration. |
| `services` | no | The Services, keyed by their service key (below), in the order they appear in the app. |
| `profiles` | no | Environment Profiles, keyed by name (below). |
| `active_profile` | no | The name of the active Profile. It must be one of `profiles`. |

### Service

Each entry under `services` is keyed by the Service's key (same rules as the Project's name; unique within the Project).

| Field | Required | Default | Value |
|---|---|---|---|
| `command` | yes | | The command line, run as `$SHELL -l -c "<command>"` in the working directory (`cmd.exe /s /c "<command>"` for a Project on Windows itself). Compose's list form (`[uvicorn, app:app, --port, "8000"]`) is joined into one quoted command line. |
| `working_dir` | yes | | The absolute working directory the command runs in, on the machine running the Service (`/home/you/code/my-saas/web` or `C:\Code\my-saas\web`). A leading `~` stands for your home folder and is resolved; export writes the resolved absolute path. |
| `run_before` | no | none | A command line run first, in the same shell as `command`, so what it sets applies to it: `nvm use`, `source ./env.sh`, `direnv export bash`. If it fails, `command` doesn't run, the Service is Failed and its log says “Run before failed”. See [Run before](#run-before). |
| `restart_time` | no | none | A local time of day, `HH:MM` in 24-hour form (e.g. `"03:00"`). Every day at that time the Service is restarted if it is Running; see [Scheduled restart](#scheduled-restart). |
| `ports` | no | none | The Service's Port, as a Compose-style list with one entry: `- "3000"`, `- "3000:3000"`, `- "127.0.0.1:3000:3000"` or `- "3000/tcp"`. The command gets the actual port as `$PORT` (`%PORT%` in cmd), and the Service counts as Running once it accepts connections. appd runs the command directly on this machine, so a different published and listening port, UDP, or more than one entry can't be used. |
| `start_all` | no | `true` | `false`: Start All skips this Service (shown as **Manual** in the app), unless something being started depends on it. |
| `depends_on` | no | none | Keys of Services of this file that must be Running (or have Exited) before this one starts, as a list or Compose's mapping form (`api: { condition: service_healthy }`). Conditions are accepted for compatibility; appd always waits until the Service is Running or has Exited. |
| `environment` | no | none | The Service's own environment variables, as `NAME: value` lines or Compose's list form (`- NAME=value`). |
| `secrets` | no | none | The Service's own Secrets, as `NAME: value` lines. |

### Environment Profile

Each entry under `profiles` is keyed by the Profile's name (any text, unique within the file). It has `environment` and `secrets`, both optional; write `{}` for a Profile with neither.

### Environment and Secrets

On every layer (Project, Service, Profile):

- `environment` is a mapping of names to values, or a list of `NAME=value` entries as in Docker Compose. Mapping values are always text: `PORT_OFFSET: 10` is the text `10`; an empty value (`DEBUG:` with nothing after it) is the empty text. List entries need `NAME=value` (use `NAME=` for empty). A name is a portable shell name: letters, digits and `_`, not starting with a digit.
- `secrets` is a mapping of names to values, like `environment`: its values are masked in the app but stored in plain text. A Secret is a variable the app masks: its value is written in the Project file and in the stored configuration **in plain text**, so keep the file to yourself. It keeps its value across an export and import.
- A name can't be both an environment variable and a Secret on the same layer.

When a Service starts, its environment is built from (later ones win): the login shell's environment, the Project's `environment`, the Service's, then the active Profile's. `PORT` is set when the Service has a Port.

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

- Fields at their default are left out (`working_dir` and `command` are always written), and environment variables and Secrets are sorted, so the same configuration always gives the same file: export, import and export again gives an identical file.
- Values that another YAML reader could take for something else than text (`true`, `no`, `8080`, `~`, a leading `-` or `#`, …) are written in double quotes.
- What isn't exported: internal identifiers, the Projects' order in the sidebar, whether a Project is a favourite, the app's settings, and logs.

## Importing

The import review shows the Project's name, Services, environment and Secrets, and checks the file with the same rules as the app's editors: names, absolute working directories, ports, Dependencies (a key no Service has, or a cycle such as `api → web → api`) and the active Profile. An invalid file is rejected with what is wrong and where, for example “Line 27, services › web › depends_on: No service in this file has the key “ap”.”

- **Name already used** by one of your Projects: choose
  - **Keep both**: the import gets a free name (`my-saas-2`); or
  - **Replace**: the existing Project takes the file's configuration and keeps its logs. Services matching by key and Profiles matching by name keep their logs; Services the file doesn't have are stopped and removed. The review lists them.

Nothing is ever overwritten without choosing Replace.

## Files from earlier versions

Earlier versions wrote a display name and `key`, a Project `path`, relative `working_dir`, Service display `name`, a `url`, and aliases such as `variables` and `cwd`. None of these is a field of the format any more: importing such a file fails on them as unknown fields. Change `key` to the Project's `name`, remove the display names, `path` and `url`, give every Service an absolute `working_dir`, and rename `cwd` to `working_dir` and `variables` to `environment` or `secrets`.

Even older files also had `localhost: 1`, `port_can_change` and `wsl: <distro>` lines; these are rejected as unknown fields as well. Delete them.

Fields added later, such as `run_before`, are only written when set. A file that has them is refused by an older appd, which doesn't know them (unknown fields are errors); update appd there, or remove the fields.
