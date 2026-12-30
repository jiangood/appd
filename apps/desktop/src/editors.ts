import { commands, type App, type Id, type VariableEdit } from "./bindings";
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
    message: "Every App, its environment and every setting will be replaced by the chosen config.json. Running apps are stopped first.",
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

// Variable rows. Parsing and validation happen in the core, on save.

let nextDraftId = 0;
const draftId = () => ++nextDraftId;

/** One variable row being edited. */
export type VariableDraft = {
  id: number;
  name: string;
  value: string;
};

export function newVariableDraft(): VariableDraft {
  return { id: draftId(), name: "", value: "" };
}

/** Every variable sorted by name. */
export function variableDrafts(
  environment: Partial<Record<string, string>>,
): VariableDraft[] {
  return Object.entries(environment)
    .toSorted(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
    .map(([name, value]) => ({
      ...newVariableDraft(),
      name,
      value: value ?? "",
    }));
}

/** The app's variables. */
export function appVariables(app: App): Partial<Record<string, string>> {
  return app.environment;
}

/** What to save; empty rows are left out. */
export function variableEdits(drafts: VariableDraft[]): VariableEdit[] {
  return drafts
    .filter((draft) => draft.name !== "" || draft.value !== "")
    .map((draft): VariableEdit => ({ name: draft.name, value: draft.value }));
}

// Each on this computer.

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
