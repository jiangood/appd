import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { useWindowNavigation } from "./navigation";
import { resetUi } from "./ui";

const press = (init: KeyboardEventInit) =>
  act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, ...init })));

function Window() {
  useWindowNavigation();
  return (
    <>
      <section data-column="list">
        <ul role="listbox" aria-label="Apps" tabIndex={0}>
          <li role="option" aria-selected="true">web</li>
          <li role="option" aria-selected="false">api</li>
        </ul>
      </section>
      <section data-column="detail">
        <div role="log" tabIndex={0} aria-label="Log" />
      </section>
    </>
  );
}

describe("window navigation", () => {
  afterEach(() => act(resetUi));

  it("moves through the list with ↑/↓ and across the columns with →/← and Escape", () => {
    render(<Window />);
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

  it("leaves modifier shortcuts untouched", () => {
    render(<Window />);
    const apps = screen.getByRole("listbox", { name: "Apps" });
    apps.focus();
    press({ key: "ArrowRight", ctrlKey: true });
    expect(document.activeElement).toBe(apps);
  });
});
