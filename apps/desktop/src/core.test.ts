import { describe, expect, it } from "vitest";
import { applyEvent, appState, viewFromSnapshot } from "./core";
import { app, emptySnapshot, status } from "./test/fixtures";

const snapshot = (apps: ReturnType<typeof app>[]) => ({ ...emptySnapshot, apps });

describe("the core view", () => {
  it("orders Apps by sort order, then key", () => {
    const view = viewFromSnapshot(
      snapshot([
        app("zed", null, { sortOrder: 1 }),
        app("blog", null, { sortOrder: 2 }),
        app("api", null, { sortOrder: 1 }),
      ]),
    );
    expect(view.apps.map((a) => a.key)).toEqual(["api", "zed", "blog"]);
  });

  it("adds, updates and removes Apps", () => {
    const shop = app("shop");
    const view = viewFromSnapshot(snapshot([shop]));

    const blog = app("blog", null, { sortOrder: 1 });
    let next = applyEvent(view, { kind: "library", event: { kind: "appAdded", app: blog, origin: "mainWindow" } });
    expect(next.apps.map((a) => a.key)).toEqual(["shop", "blog"]);

    next = applyEvent(next, {
      kind: "library",
      event: { kind: "appUpdated", app: { ...shop, key: "store" }, origin: "cli" },
    });
    expect(next.apps.map((a) => a.key)).toEqual(["store", "blog"]);

    next = applyEvent(next, { kind: "library", event: { kind: "appRemoved", id: blog.id, origin: "menuBar" } });
    expect(next.apps.map((a) => a.key)).toEqual(["store"]);
  });

  it("updates the shared environment and App statuses", () => {
    const web = app("web", 3000);
    let view = viewFromSnapshot(snapshot([web]));
    expect(appState(view, web.id)).toBe("stopped");

    view = applyEvent(view, { kind: "status", event: status(web.id, "running") });
    view = applyEvent(view, {
      kind: "library",
      event: {
        kind: "environmentUpdated",
        environment: { values: { MODE: "dev" }, secretNames: [] },
        profiles: [],
        origin: "mainWindow",
      },
    });
    expect(appState(view, web.id)).toBe("running");
    expect(view.environment.values.MODE).toBe("dev");
  });
});
