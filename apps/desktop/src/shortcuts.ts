import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useRef } from "react";
import { restart, start, startAll, stop, stopAll } from "./actions";
import { commands, type App } from "./bindings";
import { type CoreView, appStatus } from "./core";
import {
  columnOf,
  focusColumn,
  hasPrimaryModifier,
  isShortcut,
  isTextField,
  resetBadges,
  SHORTCUTS,
  stepListbox,
  trackBadgeModifiers,
} from "./keyboard";
import type { Navigator } from "./palette";
import type { AppSelection } from "./selection";
import { isStoppable } from "./status";
import { currentUi, setPaletteOpen, showAlert, showSheet } from "./ui";

export type ShortcutContext = {
  view: CoreView;
  selection: AppSelection;
  setSelection: (selection: AppSelection) => void;
  navigator: Navigator;
};

/**
 * The main window's keyboard: Ctrl+K palette, Ctrl+0 Ports, Ctrl+1…9 Apps,
 * Ctrl+[ / Ctrl+] previous / next row, Ctrl+R start/restart, Ctrl+. stop,
 * Ctrl+Shift+R / Ctrl+Shift+. Start/Stop All, Ctrl+N New App, Ctrl+/
 * shortcuts, Ctrl+W close, Ctrl+Q quit; arrows move across the columns and a list.
 */
export function useWindowShortcuts(context: ShortcutContext) {
  const latest = useRef(context);
  latest.current = context;

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      trackBadgeModifiers(event);
      if (event.defaultPrevented) return;
      if (isShortcut(event, SHORTCUTS.quit) || isShortcut(event, SHORTCUTS.closeWindow)) {
        event.preventDefault();
        void (isShortcut(event, SHORTCUTS.quit) ? commands.quitApp() : getCurrentWindow().close());
        return;
      }
      const ui = currentUi();
      if (ui.sheet || ui.alerts.length > 0) return;
      if (ui.isPaletteOpen) {
        if (isShortcut(event, SHORTCUTS.palette)) {
          event.preventDefault();
          setPaletteOpen(false);
        }
        return;
      }
      const handled = hasPrimaryModifier(event) ? runShortcut(event, latest.current) : navigate(event);
      if (handled) event.preventDefault();
    };
    const onKeyUp = (event: KeyboardEvent) => trackBadgeModifiers(event);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", resetBadges);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", resetBadges);
    };
  }, []);
}

function runShortcut(event: KeyboardEvent, context: ShortcutContext): boolean {
  const { view, selection, setSelection, navigator } = context;
  const is = (shortcut: Parameters<typeof isShortcut>[1]) => isShortcut(event, shortcut);
  const app = selection.kind === "app" ? view.apps.find((a) => a.id === selection.appId) : undefined;
  const state = app ? appStatus(view, app.id).state : null;
  const isLive = state === "starting" || state === "running";

  if (is(SHORTCUTS.palette)) setPaletteOpen(true);
  else if (is(SHORTCUTS.ports)) navigator.selectPorts();
  else if (is(SHORTCUTS.keyboardShortcuts)) showAlert({ kind: "keyboardShortcuts" });
  else if (is(SHORTCUTS.newApp)) showSheet({ kind: "addApp" });
  else if (is(SHORTCUTS.startOrRestart)) {
    if (app && state !== "stopping") void (isLive ? restart(app.id) : start(app.id, null));
  } else if (is(SHORTCUTS.stop)) {
    if (app && (isLive || state === "failed")) void stop(app.id);
  } else if (is(SHORTCUTS.startAll)) {
    if (view.apps.length > 0) void startAll();
  } else if (is(SHORTCUTS.stopAll)) {
    if (view.apps.some((a) => isStoppable(appStatus(view, a.id).state))) void stopAll();
  } else if (is(SHORTCUTS.previousApp) || is(SHORTCUTS.nextApp)) {
    if (selection.kind === "app") {
      setSelection(adjacentRow(view.apps, selection, is(SHORTCUTS.nextApp) ? 1 : -1));
    }
  } else {
    const digit = /^Digit([1-9])$/.exec(event.code);
    if (!digit || event.shiftKey || event.altKey) return false;
    const target = view.apps[Number(digit[1]) - 1];
    if (target) navigator.selectApp(target.id);
  }
  return true;
}

/** The row `offset` rows away in the Apps list ("All apps", then each App), stopping at either end. */
export function adjacentRow(apps: App[], selection: AppSelection, offset: number): AppSelection {
  const rows: Exclude<AppSelection, { kind: "none" }>[] = [
    { kind: "all" },
    ...apps.map((app) => ({ kind: "app", appId: app.id }) as const),
  ];
  const current = rows.findIndex((row) =>
    row.kind === "all" ? selection.kind === "all" : selection.kind === "app" && selection.appId === row.appId,
  );
  if (current < 0) return offset > 0 ? rows[0] : rows[rows.length - 1];
  return rows[Math.min(Math.max(current + offset, 0), rows.length - 1)];
}

function navigate(event: KeyboardEvent): boolean {
  if (event.altKey || event.shiftKey || event.metaKey || event.ctrlKey) return false;
  const focused = document.activeElement;
  if (isTextField(focused) || focused?.closest("[role=menu], [role=dialog]")) return false;
  const column = columnOf(focused);
  if (!column) return false;
  const listbox = focused?.closest("[role=listbox]");

  switch (event.key) {
    case "ArrowUp":
    case "ArrowDown":
      if (!listbox) return false;
      stepListbox(listbox, event.key === "ArrowDown" ? 1 : -1);
      return true;
    case "ArrowRight":
      return column === "sidebar" ? focusColumn("list") : column === "list" ? focusColumn("detail") : false;
    case "Enter":
      return column === "sidebar" && focused === listbox ? focusColumn("list") : false;
    case "ArrowLeft":
      return column === "list" ? focusColumn("sidebar") : column === "detail" ? focusColumn("list") : false;
    case "Escape":
      return column === "detail" ? focusColumn("list") : false;
    default:
      return false;
  }
}
