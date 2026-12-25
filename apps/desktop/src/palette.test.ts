import { describe, expect, it, vi } from "vitest";
import { viewFromSnapshot } from "./core";
import { emptyQueryResults, paletteItems, rankItems } from "./palette";
import { app, emptySnapshot, status } from "./test/fixtures";
import { currentUi, resetUi } from "./ui";

const commands = vi.hoisted(() => ({ fuzzyScores: vi.fn() }));
vi.mock("./bindings", () => ({ commands }));

const web = app("web", 3000);
const api = app("api");
const site = app("site");
const view = viewFromSnapshot({
  ...emptySnapshot,
  apps: [web, api, site],
  statuses: [status(web.id, "running")],
});
const navigator = { selectPorts: vi.fn(), selectApp: vi.fn() };

describe("palette", () => {
  it("offers the selected App's actions and jumps to the others", () => {
    const items = paletteItems(view, { kind: "app", appId: web.id }, navigator);
    const titles = emptyQueryResults(items).map((item) => item.title);
    expect(titles).toContain("Restart web");
    expect(titles).toContain("Stop web");
    expect(titles).toContain("api");
    expect(titles).toContain("New App…");
    expect(titles).toContain("Ports");
  });

  it("opens New App", () => {
    resetUi();
    const items = paletteItems(view, { kind: "all" }, navigator);
    const item = items.find((item) => item.title === "New App…");
    item?.run();
    expect(currentUi().sheet).toEqual({ kind: "addApp" });
    resetUi();
  });

  it("ranks matches with the core's scores and jumps to an App", async () => {
    const items = paletteItems(view, { kind: "all" }, navigator);
    commands.fuzzyScores.mockImplementation(async (_query: string, texts: string[]) =>
      texts.map((text) => (text.startsWith("site") ? 10 : null)),
    );
    const ranked = await rankItems("site", items);
    expect(ranked[0].title).toBe("site");
    ranked[0].run();
    expect(navigator.selectApp).toHaveBeenCalledWith(site.id);
  });
});
