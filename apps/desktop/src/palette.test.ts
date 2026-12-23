import { describe, expect, it, vi } from "vitest";
import { viewFromSnapshot } from "./core";
import { emptyQueryResults, paletteItems, rankItems } from "./palette";
import { project, service, status } from "./test/fixtures";
import { currentUi, resetUi } from "./ui";

const commands = vi.hoisted(() => ({ fuzzyScores: vi.fn() }));
vi.mock("./bindings", () => ({ commands }));

const web = service("Web", 3000);
const api = service("API");
const shop = project("Shop", 0, [web, api]);
const blog = project("Blog", 1, [service("Hugo")]);
const view = viewFromSnapshot({ projects: [shop, blog], statuses: [status(web.id, "running")], projectStates: [] });
const navigator = { selectPorts: vi.fn(), selectProject: vi.fn(), selectService: vi.fn() };

describe("palette", () => {
  it("offers the selection's actions first, then jumps; the rest only when typed for", () => {
    const items = paletteItems(view, shop, { kind: "service", serviceId: web.id }, navigator);
    const shown = emptyQueryResults(items).map((item) => [item.title, item.shortcut ?? ""]);
    expect(shown).toEqual([
      ["Restart Web", "Ctrl+R"],
      ["Stop Web", "Ctrl+."],
      ["Open Web in Terminal", ""],
      ["Web", "Ctrl+Alt+1"],
      ["API", "Ctrl+Alt+2"],
      ["New Service…", "Ctrl+Shift+N"],
      ["Start All in Shop", "Ctrl+Shift+R"],
      ["Stop All in Shop", "Ctrl+Shift+."],
      ["Blog", "Ctrl+2"],
      ["Ports", "Ctrl+0"],
      ["New Project…", "Ctrl+N"],
      ["Keyboard Shortcuts", "Ctrl+/"],
    ]);
    expect(items.some((item) => item.title === "Start Hugo" && item.id.startsWith("other:"))).toBe(true);
  });

  it("opens New Service for the selected Project", () => {
    resetUi();
    const items = paletteItems(view, shop, { kind: "all" }, navigator);
    const item = items.find((item) => item.title === "New Service…");
    expect(item?.shortcut).toBe("Ctrl+Shift+N");
    item?.run();
    expect(currentUi().sheet).toEqual({ kind: "addService", projectId: shop.id });
    resetUi();
  });

  it("ranks matches with the core's scores and the items' boosts, dropping the rest", async () => {
    const items = paletteItems(view, shop, { kind: "all" }, navigator);
    commands.fuzzyScores.mockImplementation(async (_query: string, texts: string[]) =>
      texts.map((text) => (text.startsWith("Hugo") ? 10 : text.startsWith("Start Hugo") ? 11 : null)),
    );
    const ranked = await rankItems("hugo", items);
    // The jump (boost 2) outranks the action (boost 0) it scored less than.
    expect(ranked.map((item) => item.title)).toEqual(["Hugo", "Start Hugo"]);

    ranked[0].run();
    expect(navigator.selectService).toHaveBeenCalledWith(blog.id, blog.services[0].id);
  });
});
