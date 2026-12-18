import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Toolbar } from "./Toolbar";

describe("Toolbar", () => {
  it("shows the actions and Settings at the top right, without a monitor toggle", () => {
    render(<Toolbar title="Shop" actions={<button>Start All</button>} />);

    expect(screen.getByRole("heading", { name: "Shop" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Start All" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Settings" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Monitor CPU and Memory" })).toBeNull();
  });
});
