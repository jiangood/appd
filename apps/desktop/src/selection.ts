import type { Id } from "./bindings";

/** What the log column shows: one App, every App, or nothing yet. */
export type AppSelection = { kind: "app"; appId: Id } | { kind: "all" } | { kind: "none" };

export const allApps: AppSelection = { kind: "all" };
export const noApp: AppSelection = { kind: "none" };
