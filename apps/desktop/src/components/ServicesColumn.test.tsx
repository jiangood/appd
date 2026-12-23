import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RunStats } from "../bindings";
import { viewFromSnapshot } from "../core";
import { project, run, service, status } from "../test/fixtures";
import { currentUi, resetUi } from "../ui";
import { ProjectActions, projectMenuItems } from "./ServicesColumn";

const commands = vi.hoisted(() => ({ runStats: vi.fn() }));
vi.mock("../bindings", () => ({ commands }));

function stats(changes: Partial<RunStats> = {}): RunStats {
  return {
    runId: "run-1",
    processCount: 3,
    memoryBytes: 1024 * 1024,
    cpuTimeMicroseconds: 1_000_000,
    sampledAtMicroseconds: 5_000_000,
    cpuPercent: 2.345,
    ...changes,
  };
}

describe("project menu", () => {
  it("offers Add Service and opens the Service editor for the Project", () => {
    resetUi();
    const shop = project("Shop", 0, []);
    const item = projectMenuItems(shop, true).find((item) => item !== "separator" && item.label === "Add Service…");
    expect(item).toBeDefined();
    if (item && item !== "separator") item.onSelect();
    expect(currentUi().sheet).toEqual({ kind: "addService", projectId: shop.id });
    resetUi();
  });
});

describe("ProjectActions stats", () => {
  beforeEach(() => commands.runStats.mockReset());

  it("shows Stats in the toolbar and opens its popover", async () => {
    const web = service("Web", 3000);
    const shop = project("Shop", 0, [web]);
    const view = viewFromSnapshot({
      projects: [shop],
      statuses: [status(web.id, "running", { run: run(web.id) })],
      projectStates: [],
    });
    commands.runStats.mockResolvedValue({ status: "ok", data: stats({ cpuPercent: 10 }) });

    render(<ProjectActions project={shop} view={view} />);

    const button = screen.getByRole("button", { name: "Stats of Shop" });
    expect(screen.queryByRole("dialog", { name: "Stats of Shop" })).toBeNull();

    fireEvent.click(button);

    expect(await screen.findByRole("dialog", { name: "Stats of Shop" })).toBeTruthy();
    expect((await screen.findAllByText("10%")).length).toBeGreaterThan(0);
    expect(commands.runStats).toHaveBeenCalledWith(web.id, null);
  });
});
