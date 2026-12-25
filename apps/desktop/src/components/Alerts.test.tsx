import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BlockedStart, Listener } from "../bindings";
import { viewFromSnapshot } from "../core";
import { app, emptySnapshot } from "../test/fixtures";
import { resetUi, showAlert } from "../ui";
import { Alerts } from "./Alerts";

const commands = vi.hoisted(() => ({
  startApp: vi.fn(),
  stopHolderAndStart: vi.fn(),
  stopOrphans: vi.fn(),
  leaveOrphans: vi.fn(),
}));
vi.mock("../bindings", () => ({ commands }));

const ok = { status: "ok", data: null } as const;
const web = app("web", 3000);
const view = viewFromSnapshot({ ...emptySnapshot, apps: [web] });

const listener: Listener = {
  pid: 123,
  processGroupId: 123,
  name: "python3",
  command: "python3 -m http.server 3000",
  executablePath: null,
  ports: [3000],
  workingDirectory: "/home/me/site",
  owner: { kind: "unmanaged" },
  launchdLabel: null,
  kind: "development",
  startTime: { seconds: 0, microseconds: 0 },
};

function blocked(changes: Partial<BlockedStart> = {}): BlockedStart {
  return {
    appId: web.id,
    port: 3000,
    holder: { listener, target: { kind: "thisMachine" }, owner: "Unmanaged", reasonNotStoppable: null },
    nextFreePort: 3001,
    dependents: [],
    ...changes,
  };
}

describe("Alerts", () => {
  beforeEach(() => {
    Object.values(commands).forEach((command) => command.mockResolvedValue(ok));
  });
  afterEach(() => act(resetUi));

  it("asks what to do about a taken port: stop its holder, or start on the next free one", async () => {
    render(<Alerts view={view} />);
    act(() => showAlert({ kind: "blockedStart", blocked: blocked({ dependents: ["worker"] }) }));

    const dialog = screen.getByRole("alertdialog", { name: "web can’t start: port 3000 is in use" });
    expect(dialog.textContent).toContain("It is held by python3 -m http.server 3000");
    expect(dialog.textContent).toContain("Starting on 3001: “worker” depends on it");
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Start on 3001" })));
    expect(commands.startApp).toHaveBeenCalledWith(web.id, 3001);
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("asks one question at a time, Orphans after errors", async () => {
    render(<Alerts view={view} />);
    act(() => {
      showAlert({ kind: "error", message: "The working directory /gone does not exist." });
      showAlert({ kind: "orphans", orphans: ["web", "worker"] });
    });
    fireEvent.click(screen.getByRole("button", { name: "OK" }));
    const orphans = screen.getByRole("alertdialog", { name: "2 apps from the last session are still running" });
    expect(orphans.textContent).toContain("web\nworker");
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Stop Them" })));
    expect(commands.stopOrphans).toHaveBeenCalled();
  });
});
