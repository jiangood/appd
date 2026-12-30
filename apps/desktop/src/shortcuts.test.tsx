import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CommandPalette } from "./components/CommandPalette";
import { viewFromSnapshot } from "./core";
import type { AppSelection } from "./selection";
import { adjacentRow, useWindowShortcuts } from "./shortcuts";
import { app, emptySnapshot, status } from "./test/fixtures";
import { currentUi, resetUi, showSheet, useUi } from "./ui";

const commands = vi.hoisted(() => ({
  startApp: vi.fn(),
  restartApp: vi.fn(),
  stopApp: vi.fn(),
  startAll: vi.fn(),
  stopAll: vi.fn(),
  fuzzyScores: vi.fn(),
  quitApp: vi.fn(),
}));
vi.mock("./bindings", () => ({ commands }));
const closeWindow = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ close: closeWindow }) }));

const web = app("web", 3000);
const api = app("api");
const site = app("site");
const view = viewFromSnapshot({
  ...emptySnapshot,
  apps: [web, api, site],
  statuses: [status(web.id, "running")],
});
const navigator = { selectPorts: vi.fn(), selectApp: vi.fn() };

function Window({ initial }: { initial: AppSelection }) {
  const [selection, setSelection] = useState(initial);
  const { isPaletteOpen } = useUi();
  useWindowShortcuts({ view, selection, setSelection, navigator });
  const option = (row: AppSelection, name: string) => (
    <li role="option" aria-selected={JSON.stringify(row) === JSON.stringify(selection)} onClick={() => setSelection(row)}>
      {name}
    </li>
  );
  return (
    <>
      <section data-column="list">
        <ul role="listbox" aria-label="Apps" tabIndex={0}>
          {option({ kind: "all" }, "All apps")}
          {option({ kind: "app", appId: web.id }, "web")}
          {option({ kind: "app", appId: api.id }, "api")}
        </ul>
      </section>
      <section data-column="detail">
        <div role="log" tabIndex={0} aria-label="Log" />
      </section>
      {isPaletteOpen && <CommandPalette view={view} selection={selection} navigator={navigator} />}
    </>
  );
}

const press = (init: KeyboardEventInit) => act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, ...init })));
const ok = { status: "ok", data: null } as const;

describe("window shortcuts", () => {
  beforeEach(() => {
    Object.values(commands).forEach((command) => command.mockResolvedValue(ok));
    commands.fuzzyScores.mockImplementation(async (query: string, texts: string[]) =>
      texts.map((text) => (text.toLowerCase().includes(query.toLowerCase()) ? 1 : null)),
    );
  });
  afterEach(() => {
    act(resetUi);
    vi.clearAllMocks();
  });

  it("restarts a running App with Ctrl+R, and stops it with Ctrl+.", () => {
    render(<Window initial={{ kind: "app", appId: web.id }} />);
    press({ code: "KeyR", key: "r", ctrlKey: true });
    expect(commands.restartApp).toHaveBeenCalledWith(web.id);
    press({ code: "Period", key: ".", ctrlKey: true });
    expect(commands.stopApp).toHaveBeenCalledWith(web.id);
  });

  it("selects Apps with Ctrl+1…9 and Ports with Ctrl+0", () => {
    render(<Window initial={{ kind: "all" }} />);
    press({ code: "Digit2", key: "2", ctrlKey: true });
    expect(navigator.selectApp).toHaveBeenCalledWith(site.id);
    press({ code: "Digit0", key: "0", ctrlKey: true });
    expect(navigator.selectPorts).toHaveBeenCalled();
  });

  it("does nothing under a sheet", () => {
    render(<Window initial={{ kind: "all" }} />);
    act(() => showSheet({ kind: "addApp" }));
    press({ code: "KeyR", key: "R", ctrlKey: true, shiftKey: true });
    expect(commands.startAll).not.toHaveBeenCalled();
  });

  it("leaves Ctrl+N unassigned", () => {
    render(<Window initial={{ kind: "all" }} />);
    press({ code: "KeyN", key: "n", ctrlKey: true });
    expect(currentUi().sheet).toBeNull();
  });

  it("quits with Ctrl+Q and closes the window with Ctrl+W, even under a sheet", () => {
    render(<Window initial={{ kind: "all" }} />);
    act(() => showSheet({ kind: "addApp" }));
    press({ code: "KeyQ", key: "q", ctrlKey: true });
    expect(commands.quitApp).toHaveBeenCalled();
    press({ code: "KeyW", key: "w", ctrlKey: true });
    expect(closeWindow).toHaveBeenCalled();
  });

  it("moves through the list with ↑/↓ and across the columns with →/← and Escape", () => {
    render(<Window initial={{ kind: "all" }} />);
    const apps = screen.getByRole("listbox", { name: "Apps" });
    apps.focus();
    press({ key: "ArrowDown" });
    expect(screen.getByRole("option", { name: "web" }).getAttribute("aria-selected")).toBe("true");
    press({ key: "ArrowRight" });
    expect(document.activeElement).toBe(screen.getByRole("log"));
    press({ key: "Escape" });
    expect(document.activeElement).toBe(apps);
    press({ key: "ArrowLeft" });
    expect(document.activeElement).toBe(apps);
  });

  it("steps through the rows with Ctrl+[ and Ctrl+], stopping at the ends", () => {
    expect(adjacentRow(view.apps, { kind: "all" }, 1)).toEqual({ kind: "app", appId: api.id });
    expect(adjacentRow(view.apps, { kind: "all" }, -1)).toEqual({ kind: "all" });
    expect(adjacentRow(view.apps, { kind: "app", appId: api.id }, 1)).toEqual({ kind: "app", appId: site.id });
  });

  it("opens the palette with Ctrl+K, runs the chosen item, and gives focus back", async () => {
    render(<Window initial={{ kind: "all" }} />);
    const apps = screen.getByRole("listbox", { name: "Apps" });
    apps.focus();
    press({ code: "KeyK", key: "k", ctrlKey: true });
    const field = screen.getByRole("combobox");
    expect(document.activeElement).toBe(field);
    await act(async () => fireEvent.change(field, { target: { value: "site" } }));
    const results = screen.getByRole("listbox", { name: "Results" });
    expect(within(results).getByRole("option", { selected: true }).textContent).toContain("site");
    await act(async () => fireEvent.keyDown(field, { key: "Enter" }));
    expect(navigator.selectApp).toHaveBeenCalledWith(site.id);
    expect(currentUi().isPaletteOpen).toBe(false);
  });
});
