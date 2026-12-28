import { describe, expect, it } from "vitest";
import type { AppSuggestion } from "./bindings";
import {
  directoryLabel,
  draftStartsAfter,
  mergingDrafts,
  splittingDraft,
  suggestionDrafts,
  suggestionEdits,
  variableDrafts,
  variableEdits,
} from "./editors";

function suggestion(name: string, isRecommended: boolean, port: number | null = null): AppSuggestion {
  return {
    name,
    key: name.toLowerCase(),
    workingDirectory: ".",
    commandLine: `pnpm ${name.toLowerCase()}`,
    port,
    isRecommended,
    foundIn: "package.json",
    detail: `"${name.toLowerCase()}": vite`,
  };
}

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

  it("checks the likely Suggestions and adds only the checked ones, as edited", () => {
    const [dev, build] = suggestionDrafts([suggestion("Dev", true, 5173), suggestion("Build", false)]);
    expect([dev.isChecked, build.isChecked]).toEqual([true, false]);
    expect(dev.port).toBe("5173");
    expect(suggestionEdits([{ ...dev, key: "web" }, build])).toEqual([
      { key: "web", workingDirectory: ".", commandLine: "pnpm dev", port: "5173", dependencyKeys: [] },
    ]);
  });

  it("saves Starts after as the Keys of the checked drafts only plus existing Apps", () => {
    const [api, infra, docs] = suggestionDrafts([
      suggestion("API", true),
      suggestion("Infra", true),
      suggestion("Docs", false),
    ]);
    const edits = suggestionEdits([
      { ...api, startsAfter: [infra.id, docs.id], startsAfterApps: ["db"] },
      { ...infra, key: "containers" },
      docs,
    ]);
    expect(edits.map((edit) => [edit.key, edit.dependencyKeys])).toEqual([
      ["api", ["db", "containers"]],
      ["containers", []],
    ]);
  });

  it("says when a draft already starts after another, through others", () => {
    const [web, api, infra] = suggestionDrafts([
      suggestion("Web", true),
      suggestion("API", true),
      suggestion("Infra", true),
    ]);
    const drafts = [
      { ...web, startsAfter: [api.id] },
      { ...api, startsAfter: [infra.id] },
      infra,
    ];
    expect(draftStartsAfter(drafts, drafts[0], infra)).toBe(true);
    expect(draftStartsAfter(drafts, infra, drafts[0])).toBe(false);
  });

  it("merges drafts into one where the first was, and splits it back", () => {
    const [api, postgres, temporal] = suggestionDrafts([
      suggestion("API", true),
      suggestion("postgres", false),
      suggestion("temporal", false),
    ]);
    const before = [
      { ...api, startsAfter: [postgres.id, temporal.id] },
      { ...postgres, startsAfterApps: ["db"] },
      temporal,
    ];
    const merged = { ...suggestion("Infra", true), commandLine: "pnpm dev" };
    const after = mergingDrafts(before, [postgres.id, temporal.id], merged);
    expect(after.map((draft) => [draft.key, draft.isChecked])).toEqual([
      ["api", true],
      ["infra", true],
    ]);
    expect(after[0].startsAfter).toEqual([after[1].id]);
    expect(after[1].startsAfterApps).toEqual(["db"]);

    const split = splittingDraft(after, after[1].id);
    expect(split.map((draft) => [draft.key, draft.isChecked])).toEqual([
      ["api", true],
      ["postgres", true],
      ["temporal", true],
    ]);
    expect(split[0].startsAfter).toEqual([postgres.id, temporal.id]);
  });

  it("shows working directories as full paths", () => {
    expect(directoryLabel("/srv/app")).toBe("/srv/app");
    expect(directoryLabel("")).toBe(".");
  });
});
