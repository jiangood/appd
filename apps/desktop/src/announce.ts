import type { AppRunState, Id } from "./bindings";
import type { CoreView } from "./core";
import { findApp } from "./core";
import { isActive, spokenSummary } from "./status";

// What a screen reader is told as Apps settle: Running, Exited, Failed and
// Stopped, not Starting or Stopping, so a Start All isn't a stream of speech.

export type Announcement = {
  text: string;
  /** Failed: interrupts what is being said. */
  isUrgent: boolean;
};

/** What changed between `previous` and `view`, worded for a screen reader: "web, Running". */
export function settledAnnouncements(
  previous: Map<Id, AppRunState>,
  view: CoreView,
): Announcement[] {
  const announcements: Announcement[] = [];
  for (const status of view.statuses.values()) {
    const last = previous.get(status.appId) ?? "stopped";
    previous.set(status.appId, status.state);
    if (status.state === last || (isActive(status.state) && status.state !== "running")) continue;
    const found = findApp(view, status.appId);
    if (!found) continue;
    announcements.push({
      text: `${found.app.key}, ${spokenSummary(status)}`,
      isUrgent: status.state === "failed",
    });
  }
  return announcements;
}

/** Each App's state as of `view`, so what was already so isn't announced. */
export function currentStates(view: CoreView): Map<Id, AppRunState> {
  return new Map([...view.statuses.values()].map((status) => [status.appId, status.state]));
}

const spokenListeners = new Set<(announcement: Announcement) => void>();

/** Tells a screen reader about the result of an action that changes no App. */
export function announce(text: string, isUrgent = false) {
  spokenListeners.forEach((listener) => listener({ text, isUrgent }));
}

/** Hears each `announce`; returns the unsubscribe. */
export function onAnnouncement(listener: (announcement: Announcement) => void): () => void {
  spokenListeners.add(listener);
  return () => {
    spokenListeners.delete(listener);
  };
}
