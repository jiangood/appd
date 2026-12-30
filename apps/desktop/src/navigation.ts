import { useEffect } from "react";
import { columnOf, focusColumn, isTextField, stepListbox } from "./keyboard";

/** Arrows move across the columns and through a list; Escape returns from the log to the list. */
export function useWindowNavigation() {
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || event.shiftKey || event.metaKey || event.ctrlKey) return;
      const focused = document.activeElement;
      if (isTextField(focused) || focused?.closest("[role=menu], [role=dialog]")) return;
      const column = columnOf(focused);
      if (!column) return;
      const listbox = focused?.closest("[role=listbox]");
      let handled = false;
      switch (event.key) {
        case "ArrowUp":
        case "ArrowDown":
          if (listbox) {
            stepListbox(listbox, event.key === "ArrowDown" ? 1 : -1);
            handled = true;
          }
          break;
        case "ArrowRight":
          handled = column === "list" && focusColumn("detail");
          break;
        case "ArrowLeft":
          handled = column === "detail" && focusColumn("list");
          break;
        case "Escape":
          handled = column === "detail" && focusColumn("list");
          break;
      }
      if (handled) event.preventDefault();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);
}
