import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { viewFromSnapshot } from "../core";
import { app, emptySnapshot, status } from "../test/fixtures";
import { Sidebar } from "./Sidebar";

describe("Sidebar", () => {
  it("navigates between Apps and Ports and shows how many run", () => {
    const web = app("web", 3000);
    const view = viewFromSnapshot({ ...emptySnapshot, apps: [web], statuses: [status(web.id, "running")] });
    const onSelect = vi.fn();
    render(<Sidebar view={view} selection={null} onSelect={onSelect} />);
    const rows = screen.getAllByRole("option");
    expect(rows.map((row) => row.getAttribute("aria-label"))).toEqual(["Apps", "Ports"]);
    expect(rows[0].getAttribute("aria-selected")).toBe("true");
    fireEvent.click(rows[1]);
    expect(onSelect).toHaveBeenCalledWith({ kind: "ports" });
    expect(screen.getByText("1 running")).toBeTruthy();
  });
});
