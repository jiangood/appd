import type { Id } from "./bindings";

/** What the sidebar shows besides the Apps list: Ports or the remote Files view. */
export type SidebarSelection = { kind: "ports" } | { kind: "files" } | null;

/** What the log column shows: one App, every App, or nothing yet. */
export type AppSelection = { kind: "app"; appId: Id } | { kind: "all" } | { kind: "none" };

export const allApps: AppSelection = { kind: "all" };
export const noApp: AppSelection = { kind: "none" };
