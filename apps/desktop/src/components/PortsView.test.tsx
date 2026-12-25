import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Listener, ListenerDetails } from "../bindings";
import { viewFromSnapshot } from "../core";
import { app, emptySnapshot } from "../test/fixtures";
import { currentUi, resetUi } from "../ui";
import { PortsView } from "./PortsView";

const commands = vi.hoisted(() => ({ listeners: vi.fn(), stopListener: vi.fn() }));
vi.mock("../bindings", () => ({ commands }));

const web = app("web", 3000);
const view = viewFromSnapshot({ ...emptySnapshot, apps: [web] });

function details(name: string, port: number, changes: Partial<Listener>, owner: string): ListenerDetails {
  const listener: Listener = {
    pid: port,
    processGroupId: port,
    name,
    command: `/usr/bin/${name} --port ${port}`,
    executablePath: `/usr/bin/${name}`,
    ports: [port],
    workingDirectory: "/home/me",
    owner: { kind: "unmanaged" },
    launchdLabel: null,
    kind: "development",
    startTime: { seconds: 0, microseconds: 0 },
    ...changes,
  };
  return { listener, target: { kind: "thisMachine" }, owner, reasonNotStoppable: null };
}

const runs = details("node", 3000, { owner: { kind: "run", appId: web.id, runId: "r" } }, "web");
const stray = details("python3", 8000, {}, "Unmanaged");
const systemApp = details("Spotify", 57621, { kind: "app" }, "App");

describe("PortsView", () => {
  afterEach(() => act(resetUi));

  async function renderPorts() {
    commands.listeners.mockResolvedValue({ status: "ok", data: [runs, stray, systemApp] });
    commands.stopListener.mockResolvedValue({ status: "ok", data: null });
    render(<PortsView view={view} />);
    await act(async () => {});
  }

  it("lists development servers, names a Run's Listener by its App, and folds apps away", async () => {
    await renderPorts();
    const rows = screen.getAllByRole("option");
    expect(rows.map((row) => row.getAttribute("aria-label"))).toEqual([
      "web, port 3000, node --port 3000",
      "python3, port 8000, python3 --port 8000",
    ]);
    fireEvent.click(screen.getByRole("button", { name: "Apps & System (1)" }));
    expect(screen.getAllByRole("option")).toHaveLength(3);
  });

  it("stops a Run's Listener at once, and asks before stopping any other", async () => {
    await renderPorts();
    const stops = screen.getAllByRole("button", { name: /^Stop / });
    await act(async () => fireEvent.click(stops[0]));
    expect(commands.stopListener).toHaveBeenCalledWith(runs.target, runs.listener);
    expect(currentUi().alerts).toEqual([]);
    fireEvent.click(stops[1]);
    expect(currentUi().alerts).toEqual([{ kind: "stopListener", details: stray }]);
  });
});
