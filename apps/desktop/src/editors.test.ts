import { describe, expect, it } from "vitest";
import {
  variableDrafts,
  variableEdits,
} from "./editors";

describe("editors", () => {
  it("lists variables sorted by name", () => {
    const drafts = variableDrafts({
      MODE: "dev",
      API: "http://localhost",
      TOKEN: "s3cret",
    });
    expect(drafts.map(({ name, value }) => [name, value])).toEqual([
      ["API", "http://localhost"],
      ["MODE", "dev"],
      ["TOKEN", "s3cret"],
    ]);
  });

  it("drops empty rows when saving", () => {
    const [mode] = variableDrafts({ MODE: "dev" });
    const empty = { ...mode, id: -1, name: "", value: "" };
    const edits = variableEdits([
      mode,
      { ...mode, id: -2, name: "TOKEN", value: "s3cret" },
      empty,
    ]);
    expect(edits).toEqual([
      { name: "MODE", value: "dev" },
      { name: "TOKEN", value: "s3cret" },
    ]);
  });
});
