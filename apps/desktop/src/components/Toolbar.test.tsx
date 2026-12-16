import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { isMonitoringOn, setMonitoring } from "../monitoring";
import { Toolbar } from "./Toolbar";

describe("Toolbar", () => {
  afterEach(() => act(() => setMonitoring(false)));

  it("toggles CPU and memory monitoring from the top right", () => {
    render(<Toolbar title="Shop" />);
    const monitor = screen.getByRole("button", { name: "Monitor CPU and Memory" });
    expect(monitor.getAttribute("aria-pressed")).toBe("false");
    expect(monitor.getAttribute("title")).toContain("Ctrl+Shift+M");
    expect(isMonitoringOn()).toBe(false);

    fireEvent.click(monitor);
    expect(monitor.getAttribute("aria-pressed")).toBe("true");
    expect(isMonitoringOn()).toBe(true);

    fireEvent.click(monitor);
    expect(monitor.getAttribute("aria-pressed")).toBe("false");
    expect(isMonitoringOn()).toBe(false);
  });
});
