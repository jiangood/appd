import { afterEach, describe, expect, it, vi } from "vitest";
import { start } from "./actions";
import { currentUi, resetUi } from "./ui";

const commands = vi.hoisted(() => ({ startApp: vi.fn() }));
vi.mock("./bindings", () => ({ commands }));

describe("actions", () => {
  afterEach(resetUi);

  it("reports a failure in the core's words", async () => {
    const message = "The working directory /gone does not exist.";
    commands.startApp.mockResolvedValue({ status: "error", error: { error: { kind: "workingDirectoryMissing", detail: "/gone" }, message } });
    await start("s");
    expect(currentUi().alerts).toEqual([{ kind: "error", message }]);
  });
});
