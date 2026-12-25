import {
  commands,
  type App,
  type AppSuggestion,
  type Id,
  type SuggestionEdit,
  type VariableEdit,
  type Variables,
} from "./bindings";
import { report } from "./actions";
import type { MachineRef } from "./editing";
import { showAlert } from "./ui";

/** Writes the whole configuration to a `config.json` the user picks. */
export async function exportConfig() {
  const file = await commands.chooseExportConfigFile();
  if (file) report(await commands.exportConfig(file));
}

/** Replaces the whole configuration from a `config.json`, after confirming. */
export async function importConfig() {
  const file = await commands.chooseConfigFile();
  if (!file) return;
  showAlert({
    kind: "confirm",
    title: "Replace configuration?",
    message: "Every App, Environment Profile and setting will be replaced by the chosen config.json. Running apps are stopped first.",
    confirmLabel: "Replace",
    isDestructive: true,
    onConfirm: async () => {
      const result = await commands.importConfig(file);
      if (result.status === "ok") {
        window.location.reload();
      } else {
        report(result);
      }
    },
  });
}

// What the editors work on before saving: variable rows and reviewed
// Suggestions, and the actions around them (removal, the active Profile).
// Parsing and validation happen in the core, on save.

let nextDraftId = 0;
const draftId = () => ++nextDraftId;

/** One variable row being edited. A Secret is masked until it is revealed. */
export type VariableDraft = {
  id: number;
  name: string;
  value: string;
  isSecret: boolean;
  /** Whether the configuration has a value. */
  isValueKnown: boolean;
  isRevealed: boolean;
};

export function newVariableDraft(): VariableDraft {
  return {
    id: draftId(),
    name: "",
    value: "",
    isSecret: false,
    isValueKnown: true,
    isRevealed: false,
  };
}

/** Plain variables first, then Secrets, each sorted by name. */
export function variableDrafts(
  variables: Variables | undefined,
): VariableDraft[] {
  if (!variables) return [];
  const plain = Object.entries(variables.values)
    .filter(([name]) => !variables.secretNames.includes(name))
    .toSorted(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
    .map(([name, value]) => ({
      ...newVariableDraft(),
      name,
      value: value ?? "",
    }));
  const secrets = variables.secretNames.map((name) => ({
    ...newVariableDraft(),
    name,
    value: variables.values[name] ?? "",
    isSecret: true,
    isValueKnown: name in variables.values,
  }));
  return [...plain, ...secrets];
}

/** The app's variables, as its layer. */
export function appVariables(app: App): Variables {
  return {
    values: app.environment,
    secretNames: app.secretNames ?? [],
  };
}

/** What to save; empty rows are left out. */
export function variableEdits(drafts: VariableDraft[]): VariableEdit[] {
  return drafts
    .filter((draft) => draft.name !== "" || draft.value !== "")
    .map((draft): VariableEdit => {
      return {
        name: draft.name,
        value: { kind: draft.isSecret ? "secret" : "plain", value: draft.value },
      };
    });
}

/** A Suggestion as reviewed before saving: checked or not, and edited. */
export type SuggestionDraft = {
  id: number;
  suggestion: AppSuggestion;
  isChecked: boolean;
  key: string;
  workingDirectory: string;
  commandLine: string;
  port: string;
  /** The drafts it starts after; only the checked ones are saved. */
  startsAfter: number[];
  /** The Keys of existing Apps it starts after. */
  startsAfterApps: string[];
  /** The drafts merged into this one, to split it again. */
  mergedFrom: SuggestionDraft[];
};

function suggestionDraft(suggestion: AppSuggestion): SuggestionDraft {
  return {
    id: draftId(),
    suggestion,
    isChecked: suggestion.isRecommended,
    key: suggestion.key,
    workingDirectory: suggestion.workingDirectory,
    commandLine: suggestion.commandLine,
    port: suggestion.port === null ? "" : String(suggestion.port),
    startsAfter: [],
    startsAfterApps: [],
    mergedFrom: [],
  };
}

export function suggestionDrafts(
  suggestions: AppSuggestion[],
): SuggestionDraft[] {
  return suggestions.map(suggestionDraft);
}

/** The checked drafts, to add, each starting after the checked drafts and existing Apps it picked. */
export function suggestionEdits(drafts: SuggestionDraft[]): SuggestionEdit[] {
  const checked = drafts.filter((draft) => draft.isChecked);
  const keys = new Map(checked.map((draft) => [draft.id, draft.key]));
  return checked.map(
    ({
      key,
      workingDirectory,
      commandLine,
      port,
      startsAfter,
      startsAfterApps,
    }) => ({
      key,
      workingDirectory,
      commandLine,
      port,
      dependencyKeys: [
        ...startsAfterApps,
        ...startsAfter.flatMap((id) => keys.get(id) ?? []),
      ],
    }),
  );
}

/** A draft as the Suggestion it now is, with the user's edits, to merge it. */
export function editedSuggestion(draft: SuggestionDraft): AppSuggestion {
  const port = /^\d+$/.test(draft.port.trim())
    ? Number(draft.port.trim())
    : null;
  return {
    ...draft.suggestion,
    key: draft.key,
    workingDirectory: draft.workingDirectory,
    commandLine: draft.commandLine,
    port,
  };
}

/** Replaces the drafts `ids` with one, checked, for `merged`. */
export function mergingDrafts(
  drafts: SuggestionDraft[],
  ids: number[],
  merged: AppSuggestion,
): SuggestionDraft[] {
  const parts = drafts.filter((draft) => ids.includes(draft.id));
  if (parts.length === 0) return drafts;
  const draft: SuggestionDraft = {
    ...suggestionDraft({ ...merged, isRecommended: true }),
    isChecked: true,
    startsAfter: unique(parts.flatMap((part) => part.startsAfter)).filter(
      (id) => !ids.includes(id),
    ),
    startsAfterApps: [
      ...new Set(parts.flatMap((part) => part.startsAfterApps)),
    ],
    mergedFrom: parts,
  };
  const position = drafts.indexOf(parts[0]);
  const rest = drafts.map((other) => ({
    ...other,
    startsAfter: replacing(other.startsAfter, ids, [draft.id]),
  }));
  return [...rest.slice(0, position), draft, ...rest.slice(position)].filter(
    (other) => !ids.includes(other.id),
  );
}

/** Whether `draft` was merged here and can be split back. */
export function canSplit(draft: SuggestionDraft): boolean {
  return draft.mergedFrom.length > 0;
}

/** Undoes a merge. Drafts that started after it start after all of its parts. */
export function splittingDraft(
  drafts: SuggestionDraft[],
  id: number,
): SuggestionDraft[] {
  const draft = drafts.find((draft) => draft.id === id);
  if (draft === undefined || draft.mergedFrom.length === 0) return drafts;
  const parts = draft.mergedFrom.map((part) => ({
    ...part,
    isChecked: true,
  }));
  const partIds = parts.map((part) => part.id);
  return drafts.flatMap((other) =>
    other.id === id
      ? parts
      : [
          {
            ...other,
            startsAfter: replacing(other.startsAfter, [id], partIds),
          },
        ],
  );
}

/** Whether `draft` starts after `other`, directly or through other checked drafts. */
export function draftStartsAfter(
  drafts: SuggestionDraft[],
  draft: SuggestionDraft,
  other: SuggestionDraft,
): boolean {
  const byId = new Map(drafts.filter((d) => d.isChecked).map((d) => [d.id, d]));
  const seen = new Set<number>();
  const visit = (current: SuggestionDraft): boolean =>
    current.startsAfter.some((id) => {
      if (id === other.id) return true;
      const next = byId.get(id);
      if (next === undefined || seen.has(id)) return false;
      seen.add(id);
      return visit(next);
    });
  return visit(draft);
}

function unique(ids: number[]): number[] {
  return [...new Set(ids)];
}

/** `ids` with any of `removed` replaced by `added`, once each. */
function replacing(
  ids: number[],
  removed: number[],
  added: number[],
): number[] {
  if (!ids.some((id) => removed.includes(id))) return ids;
  return unique(ids.flatMap((id) => (removed.includes(id) ? added : [id])));
}

/** The absolute working directory as shown. */
export function directoryLabel(workingDirectory: string): string {
  return workingDirectory || ".";
}

// Each on this computer.

export async function setActiveProfile(profileId: Id | null, _machineId: Id | null = null) {
  report(await commands.setActiveProfile(profileId));
}

/** Asks before removing the App, naming the Apps that depend on it. */
export async function requestRemoveApp(appId: Id, _machine: MachineRef | null = null) {
  const relations = await commands.appRelations(appId);
  if (relations.status === "error") return report(relations);
  showAlert({
    kind: "removeApp",
    appId,
    dependents: relations.data.dependents,
  });
}

export async function removeApp(appId: Id, _machineId: Id | null = null) {
  report(await commands.removeApp(appId));
}
