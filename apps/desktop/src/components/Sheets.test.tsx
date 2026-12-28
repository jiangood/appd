import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { App } from "../bindings";
import { viewFromSnapshot } from "../core";
import { app, emptySnapshot } from "../test/fixtures";
import { resetUi, showAlert, showSheet } from "../ui";
import { Alerts } from "./Alerts";
import { Sheets } from "./Sheets";

const commands = vi.hoisted(() => ({
  chooseFolder: vi.fn(),
  chooseWorkingDirectory: vi.fn(),
  scanFolder: vi.fn(),
  suggestedAppKey: vi.fn(),
  keyFromName: vi.fn(),
  addApp: vi.fn(),
  editApp: vi.fn(),
  addApps: vi.fn(),
  removeApp: vi.fn(),
  appRelations: vi.fn(),
  mergeSuggestions: vi.fn(),
  startApp: vi.fn(),
  stopApp: vi.fn(),
  restartApp: vi.fn(),
  startAll: vi.fn(),
  stopAll: vi.fn(),
}));
vi.mock("../bindings", () => ({ commands }));

const ok = <T,>(data: T) => ({ status: "ok", data }) as const;
const api = app("API", 4000);
const worker = app("Worker", null, {
  dependencies: [api.id],
  environment: { MODE: "dev", TOKEN: "s3cret" },
});
const view = viewFromSnapshot({ ...emptySnapshot, apps: [api, worker] });

function renderSheets() {
  const selected = vi.fn();
  render(<Sheets view={view} onSelectApp={selected} />);
  return selected;
}

function field(name: string) {
  return screen.getByLabelText(name) as HTMLInputElement;
}

describe("Sheets", () => {
  beforeEach(() => {
    Object.values(commands).forEach((command) => command.mockResolvedValue(ok(null)));
    commands.appRelations.mockResolvedValue(ok({ cycles: [], dependents: [] }));
  });
  afterEach(() => act(resetUi));

  it("adds an App and selects it", async () => {
    const added: App = { ...api, id: "new" };
    commands.addApp.mockResolvedValue(ok(added));
    const selected = renderSheets();
    act(() => showSheet({ kind: "addApp" }));

    fireEvent.change(field("Key"), { target: { value: "web" } });
    commands.chooseWorkingDirectory.mockResolvedValue("/tmp");
    await act(async () => fireEvent.click(screen.getByRole("button", { name: /Chooses a folder/ })));
    fireEvent.change(screen.getByLabelText("Command line"), { target: { value: "pnpm dev" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Add App" })));
    expect(selected).toHaveBeenCalledWith("new");
  });

  it("edits an App: its variables and Dependencies", async () => {
    renderSheets();
    act(() => showSheet({ kind: "editApp", appId: worker.id }));
    expect(screen.getByRole("dialog", { name: "Edit Worker" })).toBeTruthy();
    expect(field("Value of TOKEN").value).toBe("s3cret");
    fireEvent.click(screen.getByRole("button", { name: /^API/ }));
    fireEvent.change(field("Port"), { target: { value: "8080" } });
    fireEvent.change(field("Scheduled restart"), { target: { value: "03:00" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Save" })));
    expect(commands.editApp).toHaveBeenCalledWith(worker.id, {
      key: "Worker",
      workingDirectory: "/tmp",
      commandLine: "run Worker",
      port: "8080",
      variables: [
        { name: "MODE", value: "dev" },
        { name: "TOKEN", value: "s3cret" },
      ],
      dependencies: [],
      manual: false,
      runBefore: "",
      restartTime: "03:00",
    });
  });

  it("asks before removing an App, naming those that depend on it", async () => {
    render(<Alerts view={view} />);
    act(() => showAlert({ kind: "removeApp", appId: api.id, dependents: ["Worker"] }));
    const dialog = screen.getByRole("alertdialog", { name: "Remove “API”?" });
    expect(dialog.textContent).toContain("“Worker” will no longer depend on it.");
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Remove" })));
    expect(commands.removeApp).toHaveBeenCalledWith(api.id);
  });
});
