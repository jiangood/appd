import { describe, expect, it } from "vitest";
import { currentStates, settledAnnouncements } from "./announce";
import type { StatusView } from "./bindings";
import { viewFromSnapshot } from "./core";
import { app, emptySnapshot, status } from "./test/fixtures";

describe("settledAnnouncements", () => {
  const web = app("web");
  const worker = app("worker");
  const view = (statuses: StatusView[]) =>
    viewFromSnapshot({ ...emptySnapshot, apps: [web, worker], statuses });

  it("announces Apps that settle", () => {
    const states = currentStates(view([]));
    const announcements = settledAnnouncements(
      states,
      view([
        status(web.id, "running"),
        status(worker.id, "failed", { failureMessage: "Command not found." }),
      ]),
    );
    expect(announcements).toEqual([
      { text: "web, Running", isUrgent: false },
      { text: "worker, Failed, Command not found.", isUrgent: true },
    ]);
  });

  it("stays quiet for Starting, Stopping and states already announced", () => {
    const states = currentStates(view([status(web.id, "running")]));
    expect(settledAnnouncements(states, view([status(web.id, "running"), status(worker.id, "starting")]))).toEqual([]);
    expect(settledAnnouncements(states, view([status(web.id, "stopping"), status(worker.id, "starting")]))).toEqual([]);
    expect(settledAnnouncements(states, view([status(web.id, "stopped"), status(worker.id, "running")]))).toEqual([
      { text: "web, Stopped", isUrgent: false },
      { text: "worker, Running", isUrgent: false },
    ]);
  });
});
