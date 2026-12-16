import { act, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RunStats } from "../bindings";
import { viewFromSnapshot } from "../core";
import { setMonitoring } from "../monitoring";
import { project, run, service, status } from "../test/fixtures";
import { ServicesColumn } from "./ServicesColumn";
import { STATS_INTERVAL } from "./Stats";

const commands = vi.hoisted(() => ({ runStats: vi.fn() }));
vi.mock("../bindings", () => ({ commands }));

function stats(changes: Partial<RunStats> = {}): RunStats {
  return {
    runId: "run-1",
    processCount: 3,
    memoryBytes: 84.24 * 1024 * 1024,
    cpuTimeMicroseconds: 1_000_000,
    sampledAtMicroseconds: 5_000_000,
    cpuPercent: 2.345,
    ...changes,
  };
}

describe("ServicesColumn monitoring", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    act(() => setMonitoring(false));
  });
  afterEach(() => {
    act(() => setMonitoring(false));
    vi.useRealTimers();
    commands.runStats.mockReset();
  });

  const tick = () => act(async () => vi.advanceTimersByTimeAsync(STATS_INTERVAL));

  it("shows CPU and memory under every Service only while monitoring is on", async () => {
    const web = service("Web", 3000);
    const api = service("API");
    const shop = project("Shop", 0, [web, api]);
    const view = viewFromSnapshot({
      projects: [shop],
      statuses: [status(web.id, "running", { run: run(web.id) }), status(api.id, "stopped")],
      projectStates: [],
    });
    commands.runStats.mockResolvedValue({ status: "ok", data: stats() });
    render(<ServicesColumn project={shop} view={view} selection={{ kind: "all" }} onSelect={() => {}} />);

    expect(screen.queryByText("Not running")).toBeNull();
    expect(commands.runStats).not.toHaveBeenCalled();

    act(() => setMonitoring(true));
    await act(async () => {});
    expect(commands.runStats).toHaveBeenCalledTimes(1);
    expect(commands.runStats).toHaveBeenCalledWith(web.id, null);

    const webRow = screen.getByRole("option", { name: /^Web/ });
    expect(webRow.getAttribute("aria-label")).toBe(
      "Web, Running, port 3000, run Web, CPU 2.3%, memory 84.2 MB",
    );
    expect(within(webRow).getByText("2.3%")).toBeTruthy();
    expect(within(webRow).getByText("84.2 MB")).toBeTruthy();
    const apiRow = screen.getByRole("option", { name: /^API/ });
    expect(apiRow.getAttribute("aria-label")).toBe("API, Stopped, run API, Not running");
    expect(within(apiRow).getByText("Not running")).toBeTruthy();

    commands.runStats.mockResolvedValue({
      status: "ok",
      data: stats({ cpuPercent: 15.2, memoryBytes: 120 * 1024 * 1024 }),
    });
    await tick();
    expect(within(webRow).getByText("15%")).toBeTruthy();
    expect(within(webRow).getByText("120.0 MB")).toBeTruthy();

    act(() => setMonitoring(false));
    await act(async () => {});
    expect(screen.queryByText("Not running")).toBeNull();
    expect(within(webRow).queryByText("15%")).toBeNull();
    const calls = commands.runStats.mock.calls.length;
    await tick();
    await tick();
    expect(commands.runStats).toHaveBeenCalledTimes(calls);
  });

  it("shows dashes before the first sample arrives", async () => {
    const web = service("Web", 3000);
    const shop = project("Shop", 0, [web]);
    const view = viewFromSnapshot({
      projects: [shop],
      statuses: [status(web.id, "running", { run: run(web.id) })],
      projectStates: [],
    });
    let resolve!: (value: { status: "ok"; data: RunStats | null }) => void;
    commands.runStats.mockReturnValue(new Promise((done) => (resolve = done)));
    render(<ServicesColumn project={shop} view={view} selection={{ kind: "all" }} onSelect={() => {}} />);
    act(() => setMonitoring(true));

    const row = screen.getByRole("option", { name: /^Web/ });
    expect(row.getAttribute("aria-label")).toBe("Web, Running, port 3000, run Web, CPU –, memory –");
    expect(within(row).getAllByText("–")).toHaveLength(2);

    resolve({ status: "ok", data: null });
    await act(async () => {});
  });
});
