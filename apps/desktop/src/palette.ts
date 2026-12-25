import { openFolder, restart, start, startAll, stop, stopAll } from "./actions";
import { commands, type App, type AppRunState, type Id } from "./bindings";
import { type CoreView, appStatus } from "./core";
import { appShortcut, SHORTCUTS, type Shortcut, shortcutLabel } from "./keyboard";
import type { AppSelection } from "./selection";
import { isStoppable } from "./status";
import { exportConfig, importConfig } from "./editors";
import { showAlert, showSheet } from "./ui";

// What the command palette (Ctrl+K) offers: jumps to Apps, and actions on them.

/** Where the palette's jumps go; the window's selection lives in App. */
export type Navigator = {
  selectPorts: () => void;
  selectApp: (appId: Id) => void;
};

export type PaletteIcon =
  | {
      kind: "symbol";
      name: "app" | "play" | "stop" | "restart" | "terminal" | "ports" | "new" | "keyboard" | "help";
    }
  /** An App: its colour (by position) and state glyph. */
  | { kind: "app"; index: number; state: AppRunState };

export type PaletteItem = {
  /** Stable across rebuilds, e.g. `start:<app id>`. */
  id: string;
  title: string;
  subtitle?: string;
  icon: PaletteIcon;
  shortcut?: string;
  keywords?: string;
  boost?: number;
  run: () => void;
};

const label = (shortcut: Shortcut | null) => (shortcut ? shortcutLabel(shortcut) : undefined);

export const EMPTY_QUERY_LIMIT = 30;

/** Everything the palette offers for the current state. */
export function paletteItems(
  view: CoreView,
  selection: AppSelection,
  navigator: Navigator,
): PaletteItem[] {
  const items: PaletteItem[] = [];
  const selectedApp =
    selection.kind === "app" ? view.apps.find((app) => app.id === selection.appId) : undefined;
  if (selectedApp) items.push(...appActions(view, selectedApp, true));
  view.apps.forEach((app, index) => {
    if (app.id !== selectedApp?.id) {
      items.push(appJump(view, app, index, view.apps.indexOf(app) === index, navigator));
      items.push(...appActions(view, app, false));
    }
  });
  items.push({
    id: "ports",
    title: "Ports",
    subtitle: "Every listening port on this computer",
    icon: { kind: "symbol", name: "ports" },
    shortcut: label(SHORTCUTS.ports),
    keywords: "listeners",
    run: navigator.selectPorts,
  });
  items.push({
    id: "new-app",
    title: "New App…",
    icon: { kind: "symbol", name: "new" },
    shortcut: label(SHORTCUTS.newApp),
    keywords: "add create",
    run: () => showSheet({ kind: "addApp" }),
  });
  items.push({
    id: "detect-apps",
    title: "Detect Apps from Folder…",
    icon: { kind: "symbol", name: "app" },
    keywords: "scan folder detect suggestions",
    run: () => showSheet({ kind: "detectApps" }),
  });
  items.push({
    id: "environment",
    title: "Edit Environment…",
    icon: { kind: "symbol", name: "terminal" },
    keywords: "variables secrets profiles",
    run: () => showSheet({ kind: "environment" }),
  });
  items.push({
    id: "export-config",
    title: "Export Configuration…",
    icon: { kind: "symbol", name: "app" },
    keywords: "backup save config json",
    run: () => void exportConfig(),
  });
  items.push({
    id: "import-config",
    title: "Import Configuration…",
    icon: { kind: "symbol", name: "app" },
    keywords: "restore load config json",
    run: () => void importConfig(),
  });
  items.push({
    id: "keyboard-shortcuts",
    title: "Keyboard Shortcuts",
    icon: { kind: "symbol", name: "keyboard" },
    shortcut: label(SHORTCUTS.keyboardShortcuts),
    keywords: "help keys cheat sheet",
    run: () => showAlert({ kind: "keyboardShortcuts" }),
  });
  if (selectedApp) {
    items.push(...appActions(view, selectedApp, false));
  }
  return items;
}

export function emptyQueryResults(items: PaletteItem[]): PaletteItem[] {
  return items.slice(0, EMPTY_QUERY_LIMIT);
}

export async function rankItems(query: string, items: PaletteItem[]): Promise<PaletteItem[]> {
  if (!query.trim()) return emptyQueryResults(items);
  const texts = items.map((item) => `${item.title} ${item.subtitle ?? ""} ${item.keywords ?? ""}`);
  const scores = await commands.fuzzyScores(query, texts);
  return items
    .map((item, offset) => ({ item, offset, score: scores[offset] }))
    .filter((ranked): ranked is { item: PaletteItem; offset: number; score: number } => ranked.score !== null)
    .map((ranked) => ({ ...ranked, score: ranked.score + (ranked.item.boost ?? 0) }))
    .sort((a, b) => b.score - a.score || a.offset - b.offset)
    .slice(0, 50)
    .map((ranked) => ranked.item);
}

function appJump(
  view: CoreView,
  app: App,
  index: number,
  showShortcut: boolean,
  navigator: Navigator,
): PaletteItem {
  return {
    id: `app:${app.id}`,
    title: app.key,
    subtitle: app.commandLine,
    icon: { kind: "app", index, state: appStatus(view, app.id).state },
    shortcut: showShortcut ? label(appShortcut(index)) : undefined,
    keywords: `${app.key} go app open`,
    boost: 3,
    run: () => navigator.selectApp(app.id),
  };
}

function appActions(view: CoreView, app: App, isSelected: boolean): PaletteItem[] {
  const prefix = isSelected ? "" : "other:";
  const status = appStatus(view, app.id);
  const items: PaletteItem[] = [];
  const item = (action: string, title: string, icon: PaletteIcon, shortcut: Shortcut | null, run: () => void) =>
    items.push({
      id: `${prefix}${action}:${app.id}`,
      title,
      subtitle: app.key,
      icon,
      shortcut: isSelected ? label(shortcut) : undefined,
      keywords: `${app.key} app`,
      boost: isSelected ? 2 : 0,
      run,
    });
  const symbol = (name: Extract<PaletteIcon, { kind: "symbol" }>["name"]): PaletteIcon => ({ kind: "symbol", name });
  switch (status.state) {
    case "starting":
    case "running":
      item("restart", `Restart ${app.key}`, symbol("restart"), SHORTCUTS.startOrRestart, () => void restart(app.id));
      item("stop", `Stop ${app.key}`, symbol("stop"), SHORTCUTS.stop, () => void stop(app.id));
      break;
    case "stopping":
      break;
    case "failed":
      item("start", `Start ${app.key}`, symbol("play"), SHORTCUTS.startOrRestart, () => void start(app.id));
      item("dismiss", `Dismiss ${app.key}`, symbol("stop"), SHORTCUTS.stop, () => void stop(app.id));
      break;
    case "stopped":
    case "exited":
      item("start", `Start ${app.key}`, symbol("play"), SHORTCUTS.startOrRestart, () => void start(app.id));
      break;
  }
  item("edit", `Edit ${app.key}…`, symbol("terminal"), null, () => showSheet({ kind: "editApp", appId: app.id }));
  item("folder", `Open ${app.key} Folder`, symbol("terminal"), null, () =>
    void openFolder({ kind: "app", appId: app.id }, "fileManager"),
  );
  item("terminal", `Open ${app.key} in Terminal`, symbol("terminal"), null, () =>
    void openFolder({ kind: "app", appId: app.id }, "terminal"),
  );
  if (isSelected) {
    item("start-all", "Start All", symbol("play"), SHORTCUTS.startAll, () => void startAll());
    const anyStoppable = view.apps.some((other) => isStoppable(appStatus(view, other.id).state));
    if (anyStoppable) item("stop-all", "Stop All", symbol("stop"), SHORTCUTS.stopAll, () => void stopAll());
  }
  return items;
}
