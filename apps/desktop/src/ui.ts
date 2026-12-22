import { useSyncExternalStore } from "react";
import type { BlockedStart, Id, ImportPreview, ListenerDetails } from "./bindings";

/** A question or report over the main window. They are asked one at a time, in order. */
export type Alert =
  /** A failed action, e.g. a folder that no longer exists. */
  | { kind: "error"; message: string }
  /** A start blocked by a taken port: stop the holder, start elsewhere, or cancel. */
  | { kind: "blockedStart"; blocked: BlockedStart }
  /** Stopping a Listener appd didn't start. */
  | { kind: "stopListener"; details: ListenerDetails }
  /** At launch: Project files that couldn't be loaded. */
  | { kind: "unreadableFiles"; files: string[] }
  /** At launch: Services of an earlier session still running. */
  | { kind: "orphans"; orphans: string[] }
  /** Settings, on `section` if given. */
  | { kind: "settings"; section?: SettingsSection }
  /** Every shortcut, grouped (Ctrl+/). */
  | { kind: "keyboardShortcuts" }
  /** Removing a Project or Service, which stops it first. */
  | { kind: "removeProject"; projectId: Id }
  | { kind: "removeService"; serviceId: Id; dependents: string[] }
  /** A Project file that can't be imported, and why. */
  | { kind: "importFailure"; fileName: string; message: string }
  /** A yes/no question for a destructive or significant action. */
  | {
      kind: "confirm";
      title: string;
      message: string;
      confirmLabel: string;
      isDestructive?: boolean;
      onConfirm: () => void;
    };

/** The sections of Settings, in the rail's order. */
export type SettingsSection = "general" | "appearance" | "remote" | "storage";

/**
 * An editor over the main window, one at a time.
 */
export type Sheet =
  | { kind: "addProject" }
  | { kind: "editProject"; projectId: Id }
  | { kind: "addService"; projectId: Id }
  | { kind: "editService"; serviceId: Id }
  | { kind: "detectServices"; projectId: Id }
  | { kind: "environment"; projectId: Id }
  /** The review step of an import, before anything is saved. */
  | { kind: "importProject"; file: string; preview: ImportPreview }
  /** Another appd on the local network. */
  | { kind: "addServer" }
  /** A folder path typed for a remote server's editors. */
  | {
      kind: "remotePath";
      title: string;
      start: string | null;
      resolve: (path: string | null) => void;
    }
  /** A new folder's name in a remote folder. */
  | {
      kind: "newFolder";
      parent: string;
      resolve: (name: string | null) => void;
    };

/** The UI's own state, outside the core. */
export type UiState = {
  alerts: readonly Alert[];
  /** Something slow the window waits for, e.g. "Stopping services from the last session…". */
  progress: string | null;
  /** Listeners being stopped, by `listenerKey`. */
  stoppingListeners: ReadonlySet<string>;
  sheet: Sheet | null;
  /** Whether the command palette (Ctrl+K) is open. */
  isPaletteOpen: boolean;
};

const initialState: UiState = { alerts: [], progress: null, stoppingListeners: new Set(), sheet: null, isPaletteOpen: false };
let state: UiState = initialState;
const listeners = new Set<() => void>();

function update(change: Partial<UiState>) {
  state = { ...state, ...change };
  listeners.forEach((listener) => listener());
}

export function useUi(): UiState {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => state,
  );
}

export function currentUi(): UiState {
  return state;
}

export function showAlert(alert: Alert) {
  update({ alerts: [...state.alerts, alert] });
}

const keys = new WeakMap<Alert, number>();
let nextKey = 0;

/** A key that tells alerts apart, for React. */
export function alertKey(alert: Alert): number {
  let key = keys.get(alert);
  if (key === undefined) keys.set(alert, (key = nextKey++));
  return key;
}

/** Closes the alert on screen, showing the next one. */
export function dismissAlert(alert: Alert) {
  update({ alerts: state.alerts.filter((shown) => shown !== alert) });
}

export function showSheet(sheet: Sheet) {
  update({ sheet });
}

export function closeSheet() {
  update({ sheet: null });
}

/** Asks for a folder path on a remote server; `null` when cancelled. */
export function chooseRemotePath(title: string, start: string | null): Promise<string | null> {
  return new Promise((resolve) => {
    showSheet({
      kind: "remotePath",
      title,
      start,
      resolve: (path) => {
        closeSheet();
        resolve(path);
      },
    });
  });
}

/** Asks for a new folder's name inside `parent` on a remote server; `null` when cancelled. */
export function chooseNewFolderName(parent: string): Promise<string | null> {
  return new Promise((resolve) => {
    showSheet({
      kind: "newFolder",
      parent,
      resolve: (name) => {
        closeSheet();
        resolve(name);
      },
    });
  });
}

export function setPaletteOpen(isPaletteOpen: boolean) {
  update({ isPaletteOpen });
}

export function setProgress(progress: string | null) {
  update({ progress });
}

export function setStoppingListener(key: string, isStopping: boolean) {
  const stoppingListeners = new Set(state.stoppingListeners);
  if (isStopping) stoppingListeners.add(key);
  else stoppingListeners.delete(key);
  update({ stoppingListeners });
}

/** For tests. */
export function resetUi() {
  state = initialState;
}
