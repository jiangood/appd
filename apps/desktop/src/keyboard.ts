/** Whether keys typed there are text, e.g. a search or a form field. */
export function isTextField(element: Element | null): boolean {
  if (!(element instanceof HTMLElement)) return false;
  if (element.isContentEditable || element instanceof HTMLTextAreaElement) return true;
  return (
    element instanceof HTMLInputElement &&
    !["checkbox", "radio", "button", "submit", "range", "color"].includes(element.type)
  );
}

// MARK: Columns

/** A column of the main window, left to right. */
export type Column = "list" | "detail";

const columns: Column[] = ["list", "detail"];

/** The column holding `element`, from its `data-column`. */
export function columnOf(element: Element | null): Column | null {
  const column = element?.closest<HTMLElement>("[data-column]")?.dataset.column;
  return columns.includes(column as Column) ? (column as Column) : null;
}

/** Focuses the column's log, else its list, else its first control; false if it has none. */
export function focusColumn(column: Column): boolean {
  const root = document.querySelector<HTMLElement>(`[data-column="${column}"]`);
  const target =
    root?.querySelector<HTMLElement>("[role=log]") ??
    root?.querySelector<HTMLElement>("[role=listbox]") ??
    root?.querySelector<HTMLElement>("button:not(:disabled), input, [tabindex='0']");
  target?.focus();
  return target !== undefined && target !== null && document.activeElement === target;
}

/** Selects the option `offset` rows away in the listbox, stopping at either end, by clicking it as a pointer would. */
export function stepListbox(listbox: Element, offset: number) {
  const options = Array.from(listbox.querySelectorAll<HTMLElement>("[role=option]"));
  if (options.length === 0) return;
  const current = options.findIndex((option) => option.getAttribute("aria-selected") === "true");
  const next = current < 0 ? (offset > 0 ? 0 : options.length - 1) : Math.min(Math.max(current + offset, 0), options.length - 1);
  if (next === current) return;
  options[next].click();
  options[next].scrollIntoView?.({ block: "nearest" });
}
