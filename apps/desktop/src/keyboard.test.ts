import { describe, expect, it, vi } from "vitest";
import { isTextField, stepListbox } from "./keyboard";

describe("keyboard", () => {
  it("recognises text fields", () => {
    document.body.innerHTML = `<input id="text" type="text"><input id="check" type="checkbox"><textarea id="area"></textarea>`;
    expect(isTextField(document.getElementById("text"))).toBe(true);
    expect(isTextField(document.getElementById("check"))).toBe(false);
    expect(isTextField(document.getElementById("area"))).toBe(true);
    expect(isTextField(document.body)).toBe(false);
  });

  it("steps through a listbox by choosing the next option, stopping at the ends", () => {
    document.body.innerHTML = `<ul role="listbox">
      <li role="option" aria-selected="false">A</li><li role="option" aria-selected="true">B</li><li role="option" aria-selected="false">C</li>
    </ul>`;
    const listbox = document.querySelector("[role=listbox]")!;
    const options = Array.from(document.querySelectorAll<HTMLElement>("[role=option]"));
    const clicked = vi.fn();
    options.forEach((option) => option.addEventListener("click", () => clicked(option.textContent)));

    stepListbox(listbox, 1);
    expect(clicked).toHaveBeenLastCalledWith("C");
    options[1].setAttribute("aria-selected", "false");
    options[2].setAttribute("aria-selected", "true");
    stepListbox(listbox, 1);
    expect(clicked).toHaveBeenCalledTimes(1);
  });
});
